//! Derive alerts from the same de-duplicated cards the user sees. Only retain
//! the current identity and transition metadata, never a copy of chat text.
//! Consumers use a monotonically increasing watermark; reading the view twice
//! or expanding history must neither consume nor replay an event.
use super::{review, status, waiting, HashMap, Value};
use serde_json::json;

#[derive(Default)]
pub(super) struct Stream {
    epoch: Option<(bool, u64)>,
    seq: u64,
    tracks: HashMap<(String, String), Track>,
}

#[derive(PartialEq, Eq)]
enum Stage {
    Waiting,
    Working,
    Done,
    Other,
}

struct Track {
    stage: Stage,
    id: String,
    request: String,
    order: Option<u64>,
    native: bool,
    last_offer: Option<u64>,
    stamp: u64,
    hook: u64,
    turn: String,
    alert: Option<u64>,
}

fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}

impl Track {
    fn sample(row: &Value, now: u64) -> Self {
        let native = row["nativePending"] == true;
        let active = row["deadlineMs"].as_u64().is_none_or(|end| end > now);
        let stage = if row["maintenance"] == true {
            Stage::Other
        } else if waiting(row) && active && (review::actionable(row) || native) {
            Stage::Waiting
        } else if status(row) == "running"
            && (row["liveHook"] != true || field(row, "sourceId").starts_with("hooks-"))
            && row["delivery"] != "pending"
        {
            Stage::Working
        } else if status(row) == "done" && row["delivery"] != "pending" {
            Stage::Done
        } else {
            Stage::Other
        };
        Self {
            stage,
            id: field(row, "id").into(),
            request: field(row, "request").into(),
            order: row["queueOrder"].as_u64(),
            native,
            last_offer: None,
            stamp: row["updated"].as_u64().unwrap_or(0),
            hook: row["hookAt"].as_u64().unwrap_or(0),
            turn: field(row, "turnId").into(),
            alert: None,
        }
    }
    fn new_event(&self, old: Option<&Self>) -> bool {
        match self.stage {
            Stage::Waiting => {
                // The hook may be consumed before the host publishes its
                // new state. A brief delivery/idle row between the answered
                // form and this same host offer must not re-arm its chime.
                if self.native && self.order.is_some() && self.order == self.last_offer {
                    return false;
                }
                let Some(last) = old.filter(|t| t.stage == Stage::Waiting) else {
                    return true;
                };
                // A list hint and the authenticated form often arrive in either
                // order. Update its destination in place, without a second tone.
                if self.native != last.native {
                    return false;
                }
                if self.native {
                    return self.order != last.order;
                }
                self.request != last.request
            }
            Stage::Done => {
                // Historical imports and connection renewal are silent. A Stop
                // hook can be the first evidence of a task on this machine.
                let Some(last) = old else {
                    return self.hook > 0;
                };
                let hook = self.hook > last.hook && self.hook > last.stamp.saturating_add(2);
                let turn_changed = !last.turn.is_empty()
                    && !self.turn.is_empty()
                    && last.turn != self.turn
                    && self.stamp >= last.stamp;
                match last.stage {
                    Stage::Working => self.stamp >= last.stamp,
                    Stage::Waiting => {
                        hook || turn_changed || (self.id == last.id && self.stamp > last.stamp)
                    }
                    Stage::Done => hook || turn_changed,
                    Stage::Other => hook,
                }
            }
            _ => false,
        }
    }
}
impl Stream {
    pub(super) fn decorate(&mut self, view: &mut Value, epoch: u64) -> Option<String> {
        let current = (view["demo"] == true, epoch);
        let resetting = self.epoch.is_some() && self.epoch != Some(current);
        if self.epoch != Some(current) {
            self.tracks.clear();
            self.epoch = Some(current);
        }
        let now = super::deadline_ms(std::time::Duration::ZERO);
        let mut prior = std::mem::take(&mut self.tracks);
        let mut out = Vec::new();
        let rows = view["sessions"].as_array()?;
        let mut outcome = None;
        self.tracks.reserve(rows.len());
        for row in rows {
            let id = field(row, "id");
            if id.is_empty() {
                continue;
            }
            let source = field(row, "sourceId");
            let agent = field(row, "agent");
            let name = if source.is_empty() { id } else { source };
            let key = (agent.to_owned(), name.to_owned());
            // A managed process may report its real thread ID after startup.
            let prev = prior.remove(&key).or_else(|| {
                if source.is_empty() {
                    None
                } else {
                    prior.remove(&(agent.to_owned(), id.to_owned()))
                }
            });
            let mut current = Track::sample(row, now);
            // Reuse the same identity and epoch guards for silent pet cues.
            // Never put a failure, pause or cancellation in the alert stream.
            if !resetting
                && outcome.is_none()
                && super::activity::stop(row).is_some()
                && prev.as_ref().is_some_and(|p| {
                    matches!(p.stage, Stage::Working | Stage::Waiting)
                        && current.stamp >= p.stamp
                        && (p.turn.is_empty() || current.turn.is_empty() || p.turn == current.turn)
                })
            {
                outcome = Some(id.to_owned());
            }
            current.last_offer = prev.as_ref().and_then(|t| t.last_offer);
            if current.new_event(prev.as_ref()) && !(resetting && current.stage == Stage::Done) {
                self.seq += 1;
                current.alert = Some(self.seq);
            } else if let Some(old) = prev.filter(|last| last.stage == current.stage) {
                current.alert = old.alert;
            }
            if current.stage == Stage::Waiting && current.order.is_some() {
                current.last_offer = current.order;
            }
            if let Some(seq) = current.alert {
                let kind = if current.stage == Stage::Waiting {
                    "waiting"
                } else {
                    "done"
                };
                out.push(json!({"id":id,"request":current.request,"seq":seq,"kind":kind}));
            }
            self.tracks.insert(key, current);
        }
        view["alertSeq"] = json!(self.seq);
        view["alerts"] = Value::Array(out);
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(s: &mut Stream, rows: Value) -> Value {
        let mut view = json!({"sessions":rows});
        s.decorate(&mut view, 1);
        view
    }

    #[test]
    fn history_progress_failure_and_reconnect_do_not_notify() {
        let mut stream = Stream::default();
        for status in ["done", "running", "running", "stale", "error", "done"] {
            let v = sample(
                &mut stream,
                json!([{"id":"a","status":status,"updated":10,"request":"ask","summary":"progress"}]),
            );
            assert_eq!(v["alerts"], json!([]));
            assert_eq!(v["alertSeq"], 0);
        }
        let expired =
            json!({"id":"b","status":"approval","detail":"read","request":"ok","deadlineMs":1});
        let passive = json!({"id":"q","status":"question","readonly":true});
        assert_eq!(
            sample(&mut stream, json!([expired, passive]))["alertSeq"],
            0
        );
    }

    #[test]
    fn waiting_hint_to_real_form_rebinds_the_target_without_second_sound() {
        let mut s = Stream::default();
        let waiting = json!({"id":"old","sourceId":"zcode:orig","status":"question","nativePending":true,"readonly":true,"queueOrder":1});
        let first = sample(&mut s, json!([waiting]));
        assert_eq!(first["alertSeq"], 1);
        assert_eq!(first["alerts"][0]["kind"], "waiting");
        let mut prompt = json!({"id":"hook","sourceId":"zcode:orig","status":"question","request":"r","options":["笑话 1","笑话 2"]});
        for _ in 0..3 {
            let v = sample(&mut s, json!([prompt]));
            assert_eq!(v["alertSeq"], 1);
            assert_eq!(v["alerts"][0]["id"], "hook");
            assert_eq!(v["alerts"][0]["request"], "r");
        }
        prompt["request"] = json!("next");
        assert_eq!(sample(&mut s, json!([prompt]))["alertSeq"], 2);
        let old = json!({"id":"old","sourceId":"zcode:orig","status":"done","updated":1});
        assert_eq!(sample(&mut s, json!([old]))["alertSeq"], 2);
    }

    #[test]
    fn slow_host_cannot_ring_again_for_the_just_answered_offer() {
        let mut s = Stream::default();
        let form = json!({"id":"a","sourceId":"zcode:orig","status":"question","request":"one","queueOrder":7,"canText":true});
        let delivery = json!({"id":"a","sourceId":"zcode:orig","status":"running","liveHook":true});
        let mut delayed = json!({"id":"b","sourceId":"zcode:orig","status":"question","nativePending":true,"queueOrder":7});
        assert_eq!(sample(&mut s, json!([form]))["alertSeq"], 1);
        sample(&mut s, json!([delivery]));
        let repeated = sample(&mut s, json!([delayed]));
        assert_eq!(repeated["alertSeq"], 1);
        assert_eq!(repeated["alerts"], json!([]));
        assert_eq!(repeated["sessions"][0]["nativePending"], true);
        delayed["queueOrder"] = json!(8);
        assert_eq!(sample(&mut s, json!([delayed]))["alertSeq"], 2);
    }

    #[test]
    fn waiting_and_completion_survive_coalesced_reads_and_follow_the_full_source() {
        let mut s = Stream::default();
        sample(
            &mut s,
            json!([{"id":"a","sourceId":"codex:abc","status":"running","updated":3}]),
        );
        let mut done = json!({"id":"b","sourceId":"codex:abc","status":"done","updated":4});
        let q = json!({"id":"q","status":"approval","request":"once","detail":"查看地图"});
        let alerts = sample(&mut s, json!([q, done]));
        assert_eq!(alerts["alerts"][0]["kind"], "waiting");
        assert_eq!(alerts["alerts"][1]["kind"], "done");
        assert_eq!(alerts["alertSeq"], 2);
        done["hookAt"] = json!(5);
        done["request"] = json!("new");
        let repeat = sample(&mut s, json!([q, done]));
        assert_eq!(repeat["alertSeq"], 2);
        assert_eq!(repeat["alerts"][1]["request"], "new");
        let mut next = json!({"sessions":[done]});
        s.decorate(&mut next, 2);
        assert_eq!(next["alertSeq"], 2);
        s.decorate(&mut next, 2);
        assert_eq!(next["alertSeq"], 2);
    }

    #[test]
    fn change_of_turn_without_progress_is_seen_once_and_only_for_new_work() {
        let mut s = Stream::default();
        let mut row = json!({"id":"abc","status":"done","turnId":"one","updated":70});
        assert_eq!(sample(&mut s, json!([row]))["alertSeq"], 0);
        row["updated"] = json!(90);
        assert_eq!(sample(&mut s, json!([row]))["alertSeq"], 0);
        row["turnId"] = json!("two");
        assert_eq!(sample(&mut s, json!([row]))["alertSeq"], 1);
        assert_eq!(sample(&mut s, json!([row]))["alertSeq"], 1);
    }
}
