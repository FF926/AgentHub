//! Ordering belongs to the request, not the last chat message. Do not
//! conflate equal titles, equal commands, or simultaneous arrivals.
use super::{deadline_ms, status, waiting, HashMap, Value};
use std::time::Duration;

pub(super) fn local_order(token: &str) -> Option<u64> {
    let (pid, suffix) = token.split_once('-')?;
    if pid.parse::<u32>().ok()? != std::process::id() {
        return None;
    }
    u64::from_str_radix(suffix, 16).ok()
}

pub(super) fn stamp_offers(
    seq: &mut u64,
    old: &HashMap<String, Value>,
    new: &mut HashMap<String, Value>,
) {
    let mut live = new
        .iter_mut()
        .filter(|(_, v)| v["interaction"].is_object() || v["needsAttention"] == true)
        .collect::<Vec<_>>();
    live.sort_by_key(|(id, v)| (v["batchOrder"].as_u64(), *id));
    for (sid, row) in live {
        row.as_object_mut().unwrap().remove("batchOrder");
        let n = old
            .get(sid)
            .filter(|prior| {
                // A list event may precede a structured form. Upgrading
                // that same notice should not reorder it or sound again.
                (prior["interaction"] == row["interaction"]
                    || (prior["interaction"].is_null()
                        && prior["needsAttention"] == true
                        && row["interaction"].is_object()))
                    && prior["targetKey"] == row["targetKey"]
                    && prior["cwd"] == row["cwd"]
            })
            .and_then(|v| v["queueOrder"].as_u64())
            .unwrap_or_else(|| {
                *seq += 1;
                *seq
            });
        row["queueOrder"] = Value::from(n);
    }
}

pub(super) fn actionable(r: &Value) -> bool {
    r["readonly"] != true
        && r["delivery"] != "pending"
        && r["request"].as_str().is_some_and(|s| !s.is_empty())
        && match status(r) {
            "approval" => r["detail"].as_str().is_some_and(|s| !s.trim().is_empty()),
            "question" => {
                r["canSkip"] == true
                    || r["canReturn"] == true
                    || r["canText"] == true
                    || r["options"].as_array().is_some_and(|a| !a.is_empty())
            }
            _ => false,
        }
}

pub(super) fn order(rows: &mut Value) {
    let Some(rows) = rows.as_array_mut() else {
        return;
    };
    for r in rows
        .iter_mut()
        .filter(|r| r["inputSignal"] == true && !waiting(r))
    {
        let sequence = r["queueOrder"].clone();
        super::invalidate(r);
        r["queueOrder"] = sequence;
        r["status"] = Value::from("question");
        r["nativePending"] = Value::Bool(true);
        r["readonly"] = Value::Bool(true);
        if r["agent"] == "Codex" {
            r["summary"] = Value::from("Codex 有提问，请在原会话确认");
        }
        r["replyHint"] = Value::from(if r["agent"] == "Codex" {
            "尚未接到实时问卷，请回 Codex 确认。"
        } else {
            "原客户端正在等待输入，请在原窗口回答。"
        });
    }
    // First sort by arrival for live prompts, then by recency for activity.
    // Deterministic id tie-break for earlier data without an arrival sequence.
    rows.sort_by_cached_key(|r| {
        let live = actionable(r);
        let rank = match status(r) {
            _ if live => 0,
            "approval" | "question" => 1,
            "error" => 2,
            "running" => 3,
            _ => 4,
        };
        let time = if live || r["nativePending"] == true {
            r["queueOrder"].as_u64().unwrap_or(u64::MAX)
        } else {
            u64::MAX - r["updated"].as_u64().unwrap_or(0)
        };
        (rank, time, r["id"].as_str().unwrap_or_default().to_owned())
    });
}

pub(super) fn check(row: &Value, j: &Value) -> Result<(), String> {
    if !waiting(row) {
        return Ok(());
    }
    if row["deadlineMs"]
        .as_u64()
        .is_some_and(|end| end <= deadline_ms(Duration::ZERO))
    {
        return Err("请求已过期，请在原客户端核对。".into());
    }
    if j.get("allow").is_some() && j["op"] != "approve"
        || j.get("text").is_some() && j["op"] != "send"
    {
        return Err("请一次只提交一种决定。".into());
    }
    Ok(())
}

pub(super) fn activity(rows: &Value, mut pet: Value) -> Value {
    let now = deadline_ms(Duration::ZERO);
    let mut running = 0_u64;
    let mut count = 0_u64;
    let mut cue = String::new();
    let mut target = None;
    // The same ordered, de-duplicated cards are used for the island, pet
    // and review queue. A passive mirror cannot overtake an active form.
    for row in rows.as_array().into_iter().flatten() {
        if row["maintenance"] == true {
            continue;
        }
        if (actionable(row) || (row["nativePending"] == true && waiting(row)))
            && row["deadlineMs"].as_u64().is_none_or(|end| end > now)
        {
            if count == 0 {
                target = Some(row);
                cue = if row["nativePending"] == true {
                    format!("pending:{}:{}", row["id"], row["queueOrder"])
                } else {
                    row["request"].as_str().unwrap_or_default().to_owned()
                };
            }
            count += 1;
        } else if status(row) == "running"
            && row["liveHook"] != true
            && row["delivery"] != "pending"
        {
            target.get_or_insert(row);
            running += 1;
        }
    }
    let state = target.map(status).unwrap_or("idle");
    for field in ["id", "request"] {
        pet[field] = Value::from(
            target
                .and_then(|row| row[field].as_str())
                .unwrap_or_default(),
        );
    }
    pet["state"] = Value::from(state);
    // Stable per-state keys shared with both clients. Pose is the legacy
    // animation clock. Several moods may intentionally share one sprite row.
    pet["mood"] = Value::from(match state {
        "approval" => 11,
        "question" => 2,
        "running" => match target.and_then(|row| row["petActivity"].as_str()) {
            Some("thinking") => 7,
            Some("reading") => 8,
            Some("writing") => 9,
            Some("executing") => 10,
            _ => 1,
        },
        _ => 0,
    });
    pet["pose"] = Value::from(match state {
        "approval" => 7,
        "question" => 4,
        _ => running.min(3),
    });
    pet["count"] = Value::from(count);
    pet["cue"] = Value::from(cue);
    pet["running"] = Value::from(running);
    pet
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{empty, merge, Action, Entry, Hub};
    use serde_json::json;
    use std::sync::mpsc;

    fn insert(h: &mut Hub, id: &str, source: &str, status: &str) -> mpsc::Receiver<Action> {
        let mut row = empty(id);
        let (tx, rx) = mpsc::channel();
        merge(
            &mut row,
            &json!({"agent":"Claude Code","sourceId":source,"status":status,"updated":42,"detail":"读入中文路径","canSkip":true,"canReturn":true,"approvalTarget":"测试"}),
            h.token(),
            false,
        );
        h.items.insert(
            id.into(),
            Entry {
                row,
                sender: Some(tx),
                key: None,
            },
        );
        rx
    }
    #[test]
    fn stable_fifo_including_overlapping_requests_and_read_only_mirrors() {
        let mut h = Hub::default();
        let z = insert(&mut h, "z", "claude:main", "approval");
        let _a = insert(&mut h, "a", "claude:next", "question");
        let _b = insert(&mut h, "b", "claude:main", "approval");
        let _obs = insert(&mut h, "obs", "claude:mirror", "question");
        h.items.get_mut("obs").unwrap().row["readonly"] = json!(true);
        let token = h.token();
        merge(
            &mut h.items.get_mut("z").unwrap().row,
            &json!({"updated":510,"title":"后续更新"}),
            token,
            false,
        );
        let ordered = h.snapshot();
        let rows = &ordered["sessions"];
        assert_eq!(rows.as_array().unwrap().len(), 3);
        assert_eq!(rows[0]["id"], "z");
        assert_eq!(rows[1]["id"], "a");
        assert_eq!(rows[2]["id"], "obs");
        assert_eq!(rows[0]["queueOrder"], 1);
        let key = rows[0]["request"].as_str().unwrap();
        let command = json!({"id":"z","request":key,"op":"returnNative"});
        assert!(h
            .apply(
                &json!({"id":"b","request":h.items["b"].row["request"],"op":"approve","allow":true})
            )
            .is_err());
        h.apply(&command).unwrap();
        assert!(h.apply(&command).is_err());
        assert_eq!(
            z.try_recv().unwrap(),
            Action::ReturnNative {
                request: key.into()
            }
        );
        assert!(z.try_recv().is_err());
        for field in ["canReturn", "approvalTarget", "queueOrder", "deadlineMs"] {
            assert!(h.items["z"].row[field].is_null());
        }
        let next = h.snapshot();
        assert_eq!(next["sessions"][0]["id"], "a");
        assert_eq!(next["sessions"][1]["id"], "b");
    }

    #[test]
    fn renewed_offers_get_fresh_order_but_background_refresh_does_not() {
        let mut n = 4;
        let mut offers = HashMap::from([
            (
                "b".into(),
                json!({"batchOrder":0,"interaction":{"offerId":"A"}}),
            ),
            (
                "a".into(),
                json!({"batchOrder":1,"interaction":{"offerId":"B"}}),
            ),
        ]);
        stamp_offers(&mut n, &HashMap::new(), &mut offers);
        assert_eq!(offers["b"]["queueOrder"], 5);
        assert_eq!(offers["a"]["queueOrder"], 6);
        let mut next = offers.clone();
        next.get_mut("a").unwrap()["updated"] = json!(999);
        next.get_mut("b").unwrap()["interaction"]["offerId"] = json!("C");
        stamp_offers(&mut n, &offers, &mut next);
        assert_eq!(next["a"]["queueOrder"], 6);
        assert_eq!(next["b"]["queueOrder"], 7);
        let mut moved = next.clone();
        moved.get_mut("a").unwrap()["targetKey"] = json!("new workspace");
        stamp_offers(&mut n, &next, &mut moved);
        assert_eq!(moved["a"]["queueOrder"], 8);
    }

    #[test]
    fn reject_ambiguous_or_expired_decisions_before_dispatch() {
        let mut h = Hub::default();
        let rx = insert(&mut h, "x", "a:x", "approval");
        let key = h.items["x"].row["request"].clone();
        for mut j in [
            json!({"op":"approve"}),
            json!({"op":"returnNative","allow":false}),
            json!({"op":"approve","allow":true,"text":"ok"}),
            json!({"op":"skip"}),
        ] {
            j["id"] = json!("x");
            j["request"] = key.clone();
            assert!(h.apply(&j).is_err());
        }
        h.items.get_mut("x").unwrap().row["deadlineMs"] = json!(deadline_ms(Duration::ZERO));
        assert!(h
            .apply(&json!({"op":"approve","id":"x","request":key,"allow":true}))
            .is_err());
        assert!(rx.try_recv().is_err());
        let token = h.token();
        let r = &mut h.items.get_mut("x").unwrap().row;
        merge(
            r,
            &json!({"status":"approval","detail":"长".repeat(4097)}),
            token,
            false,
        );
        assert_eq!(r["readonly"], true);
        assert_eq!(r["request"], "");
        assert!(!actionable(r));
    }

    #[test]
    fn pet_counts_only_visible_work_and_alerts_only_on_the_first_live_token() {
        let mut h = Hub::default();
        let state = |h: &Hub| activity(&h.snapshot()["sessions"], json!({}));
        assert_eq!(state(&h)["pose"], 0);
        let _rx = insert(&mut h, "a", "a:x", "running");
        let _copy = insert(&mut h, "copy", "a:x", "running");
        let _child = insert(&mut h, "child", "a:y", "running");
        h.hide_child("a:y");
        assert_eq!(state(&h)["pose"], 1);
        let _b = insert(&mut h, "b", "a:b", "running");
        assert_eq!(state(&h)["pose"], 2);
        let _c = insert(&mut h, "c", "a:c", "running");
        let _d = insert(&mut h, "d", "a:d", "running");
        assert_eq!(state(&h)["pose"], 3);
        assert_eq!(state(&h)["running"], 4);
        let _q = insert(&mut h, "q", "a:q", "question");
        let cue = state(&h)["cue"].clone();
        let _r = insert(&mut h, "r", "a:r", "approval");
        assert_eq!(state(&h)["count"], 2);
        assert_eq!(state(&h)["pose"], 4);
        assert_eq!(state(&h)["cue"], cue);
        h.apply(&json!({"id":"q","request":cue,"op":"skip"}))
            .unwrap();
        assert_ne!(state(&h)["cue"], cue);
        assert_eq!(state(&h)["count"], 1);
    }
}
