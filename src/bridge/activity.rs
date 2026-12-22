//! A completion is a short view of a real alert. Do not infer one from the
//! absence of running sessions (e.g. disconnect, process exit, log rotation).
use super::{mutate, thread, Value};
use std::time::{Duration, Instant};

const HOLD: Duration = Duration::from_secs(6);

pub(super) fn stop(row: &Value) -> Option<(&'static str, u8)> {
    if row["maintenance"] == true || row["delivery"] == "pending" {
        return None;
    }
    match super::status(row) {
        "error" => Some(("error", 12)),
        "stale" if row["petActivity"] == "paused" => Some(("paused", 13)),
        "stale" if row["petActivity"] == "cancelled" => Some(("cancelled", 14)),
        _ => None,
    }
}

enum Cue {
    Done(u64, u8),
    Stopped(String, &'static str, u8, u64),
}

#[derive(Default)]
pub(super) struct Completion {
    cursor: u64,
    stops: u64,
    active: Option<(Cue, Instant)>,
    armed: bool,
}

impl Completion {
    pub(super) fn decorate(&mut self, view: &mut Value, outcome: Option<String>) {
        self.project(view, Instant::now(), outcome);
        if self.active.is_none() || self.armed {
            return;
        }
        // One bounded sleeper for an entire burst. No idle polling, no
        // callback under the hub lock, and no thread for history imports.
        self.armed = thread::Builder::new()
            .name("island-expiry".into())
            .spawn(expire)
            .is_ok();
        if !self.armed {
            // Avoid leaving a permanent success marker if resources run out.
            self.active = None;
            let pet = view["pet"].take();
            view["pet"] = super::review::activity(&view["sessions"], pet);
        }
    }

    fn project(&mut self, view: &mut Value, now: Instant, outcome: Option<String>) {
        let last = self.cursor;
        self.cursor = view["alertSeq"].as_u64().unwrap_or_default();
        if view["pet"]["count"].as_u64().unwrap_or_default() > 0 {
            self.active = None;
            return;
        }
        let events = view["alerts"].as_array().map_or(&[][..], Vec::as_slice);
        let rows = view["sessions"].as_array().map_or(&[][..], Vec::as_slice);
        // Events are in visible row order (most recent completion first).
        // Do not play an older finish once the selected conversation changes.
        if let Some(id) = outcome {
            if let Some((state, mood)) = rows.iter().find(|r| r["id"] == id).and_then(stop) {
                self.stops += 1;
                self.active = Some((Cue::Stopped(id, state, mood, self.stops), now + HOLD));
            }
        } else if let Some(seq) = events
            .iter()
            .filter(|e| e["kind"] == "done")
            .filter_map(|e| e["seq"].as_u64())
            .find(|&seq| seq > last && seq <= self.cursor)
        {
            let mood = if view["pet"]["running"] == 0 { 4 } else { 3 };
            self.active = Some((Cue::Done(seq, mood), now + HOLD));
        }
        let Some((cue, until)) = &self.active else {
            return;
        };
        let (row, state, mood, seq) = match cue {
            Cue::Done(seq, mood) => {
                let event = events
                    .iter()
                    .find(|e| e["kind"] == "done" && e["seq"] == *seq);
                let row = event.and_then(|e| {
                    rows.iter().find(|r| {
                        r["id"] == e["id"]
                            && r["request"].as_str().unwrap_or_default() == e["request"]
                            && r["status"] == "done"
                            && r["maintenance"] != true
                            && r["delivery"] != "pending"
                    })
                });
                (row, "done", *mood, *seq)
            }
            Cue::Stopped(id, state, mood, seq) => {
                let row = rows
                    .iter()
                    .find(|r| r["id"] == id.as_str() && stop(r) == Some((*state, *mood)));
                (row, *state, *mood, *seq)
            }
        };
        let Some(row) = row.filter(|_| now < *until) else {
            self.active = None;
            return;
        };
        let id = row["id"].clone();
        let req = Value::from(row["request"].as_str().unwrap_or_default());
        let pet = &mut view["pet"];
        pet["state"] = Value::from(state);
        pet["mood"] = Value::from(mood);
        pet["pose"] = Value::from(5);
        pet["id"] = id;
        pet["request"] = req;
        pet["cue"] = Value::from(format!("{state}:{seq}"));
    }

    fn timeout(&mut self, now: Instant) -> (Option<Duration>, bool) {
        if let Some((_, until)) = self.active {
            if until > now {
                return (Some(until - now), false);
            }
        }
        self.armed = false;
        (None, self.active.take().is_some())
    }
}

fn expire() {
    while let Some(delay) = mutate(|h| {
        let (delay, expired) = h.completion.timeout(Instant::now());
        if expired && !h.stopping {
            h.changed();
        }
        delay
    }) {
        thread::sleep(delay);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{alerts, review};
    use serde_json::json;
    #[derive(Default)]
    struct Screen(Completion, alerts::Stream);

    impl Screen {
        fn sample(&mut self, mut rows: Value, now: Instant) -> Value {
            review::order(&mut rows);
            let mut view = json!({"pet":review::activity(&rows,json!({})), "sessions":rows});
            let outcome = self.1.decorate(&mut view, 1);
            self.0.project(&mut view, now, outcome);
            view
        }
    }

    #[test]
    fn completion_is_explicit_short_and_returns_to_concurrent_work() {
        let mut ui = Screen::default();
        let t = Instant::now();
        let mut a = json!({"id":"a","status":"running","updated":1,"request":"r"});
        let b = json!({"id":"b","status":"running","updated":1});
        assert_eq!(ui.sample(json!([a, b]), t)["pet"]["pose"], 2);
        a["status"] = json!("done");
        a["updated"] = json!(2);
        let v = ui.sample(json!([a, b]), t);
        assert_eq!(v["pet"]["state"], "done");
        assert_eq!(v["pet"]["mood"], 3);
        assert_eq!(v["pet"]["id"], "a");
        assert_eq!(v["pet"]["request"], "r");
        assert_eq!(v["pet"]["running"], 1);
        let later = t + Duration::from_secs(5);
        assert_eq!(ui.sample(json!([a, b]), later)["pet"]["pose"], 5);
        assert_eq!(ui.0.timeout(later), (Some(Duration::from_secs(1)), false));
        assert_eq!(ui.0.timeout(t + HOLD), (None, true));
        let v = ui.sample(json!([a, b]), t + HOLD);
        assert_eq!(v["pet"]["id"], "b");
        assert_eq!(v["pet"]["state"], "running");
        assert_eq!(ui.0.timeout(t + HOLD), (None, false));
    }

    #[test]
    fn approval_and_question_outrank_done_in_queue_order_and_never_reveal_old_success() {
        let mut ui = Screen::default();
        let t = Instant::now();
        let a = json!({"id":"a","request":"r1","status":"approval","queueOrder":2,"detail":"read"});
        let q = json!({"id":"b","request":"r2","status":"question","queueOrder":1,"canText":true});
        let mut c = json!({"id":"c","status":"running"});
        ui.sample(json!([c]), t);
        c["status"] = json!("done");
        let v = ui.sample(json!([a, c, q]), t);
        assert_eq!(v["pet"]["state"], "question");
        assert_eq!(v["pet"]["mood"], 2);
        assert_eq!(v["pet"]["count"], 2);
        assert_eq!(v["pet"]["request"], "r2");
        let v = ui.sample(json!([a, c]), t);
        assert_eq!(v["pet"]["state"], "approval");
        assert_eq!(v["pet"]["mood"], 11);
        assert_eq!(v["pet"]["pose"], 7);
        assert_eq!(v["pet"]["id"], "a");
        assert_eq!(ui.sample(json!([c]), t)["pet"]["state"], "idle");
    }

    #[test]
    fn phases_and_silent_outcomes_keep_their_own_identity() {
        let t = Instant::now();
        for (hint, mood) in [
            ("", 1),
            ("thinking", 7),
            ("reading", 8),
            ("writing", 9),
            ("executing", 10),
        ] {
            let mut ui = Screen::default();
            let v = ui.sample(
                json!([{"id":"a","status":"running","petActivity":hint,"summary":"cancelled"}]),
                t,
            );
            assert_eq!(v["pet"]["mood"], mood);
            assert_eq!(v["alerts"], json!([]));
            let v = ui.sample(json!([{"id":"a","status":"done"}]), t);
            assert_eq!(v["pet"]["mood"], 4);
        }
        for (status, state, mood) in [
            ("error", "error", 12),
            ("stale", "paused", 13),
            ("stale", "cancelled", 14),
        ] {
            let mut ui = Screen::default();
            let rows = json!([{"id":"a","status":status,"petActivity":state}]);
            assert_eq!(ui.sample(rows.clone(), t)["pet"]["mood"], 0);
            ui.sample(json!([{"id":"a","status":"running"}]), t);
            let v = ui.sample(rows.clone(), t);
            assert_eq!(v["pet"]["state"], state);
            assert_eq!(v["pet"]["mood"], mood);
            assert_eq!(v["alerts"], json!([]));
            assert_eq!(v["alertSeq"], 0);
            assert_eq!(ui.sample(rows.clone(), t)["pet"]["cue"], v["pet"]["cue"]);
            assert_eq!(ui.sample(rows, t + HOLD)["pet"]["mood"], 0);
        }
    }

    #[test]
    fn history_compaction_failure_stale_removal_and_expiry_never_celebrate() {
        let mut ui = Screen::default();
        let t = Instant::now();
        for row in [
            json!({"id":"a","status":"done"}),
            json!({"id":"a","status":"running","maintenance":true}),
            json!({"id":"a","status":"done","maintenance":true,"hookAt":40}),
            json!({"id":"a","status":"error"}),
            json!({"id":"a","status":"stale"}),
            json!({"id":"a","status":"question","canText":true,"request":"gone","deadlineMs":1}),
        ] {
            let v = ui.sample(json!([row]), t);
            assert_eq!(v["pet"]["state"], "idle");
            assert_eq!(v["alerts"], json!([]));
        }
        ui.sample(json!([{"id":"a","status":"running"}]), t);
        assert_eq!(ui.sample(json!([]), t)["pet"]["pose"], 0);
        ui.sample(json!([{"id":"a","status":"running"}]), t);
        let v = ui.sample(json!([{"id":"a","status":"done","maintenance":true}]), t);
        assert_eq!(v["pet"]["pose"], 0);
        assert_eq!(v["alertSeq"], 0);
    }
}
