//! A desktop extension, a managed process, its local transcript and hooks can
//! all report one conversation. Only one of their action channels is shown.
//! No draft, request, permission or session identity crosses between entries.
use super::*;
use std::cmp::Reverse;
use std::collections::hash_map::Entry as Slot;

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or("")
}

impl Entry {
    // Agent-specific source IDs include their namespace and the full client
    // ID. Never group by project, text, display suffix or an empty ID.
    fn identity(&self) -> (&str, &str) {
        let source = text(&self.row, "sourceId");
        let key = if !source
            .split_once(':')
            .is_some_and(|(_, sid)| !sid.is_empty() && !sid.ends_with('…'))
            || self.key.as_deref().is_some_and(|k| k != source)
        {
            text(&self.row, "id")
        } else {
            source
        };
        (text(&self.row, "agent"), key)
    }

    fn priority(&self) -> (u8, u64, Reverse<u64>, &str) {
        let updated = self.row["updated"].as_u64().unwrap_or(0);
        let rank = if self.sender.is_some() && waiting(&self.row) {
            0 // Each blocking question retains its own token and receiver.
        } else if self.sender.is_some() && self.row["liveHook"] != true {
            1
        } else if self.key.is_some() {
            2 // Preserve the observed row for reconnect after a process exits.
        } else if self.row["liveHook"] != true {
            3
        } else {
            4
        };
        (
            rank,
            if rank == 0 {
                self.row["queueOrder"].as_u64().unwrap_or(updated)
            } else {
                0
            },
            Reverse(updated),
            text(&self.row, "id"),
        )
    }
}

impl Hub {
    pub(super) fn hidden(&self, row: &Value) -> bool {
        row["hiddenChild"] == true
            || (!self.testing && self.hidden_children.contains_key(text(row, "sourceId")))
    }

    pub(super) fn hide_child(&mut self, key: &str) {
        // Keep recent exclusions for later hook/desktop updates. The list is
        // scoped to the current observation generation and contains no text.
        if self.hidden_children.len() >= 1024 && !self.hidden_children.contains_key(key) {
            if let Some(old) = self
                .hidden_children
                .iter()
                .min_by_key(|(_, t)| **t)
                .map(|(k, _)| k.clone())
            {
                self.hidden_children.remove(&old);
            }
        }
        self.hidden_children.insert(key.into(), now());
        self.codex_inputs.remove(key);
        let retired: Vec<_> = self
            .items
            .iter()
            .filter(|(_, e)| e.row["sourceId"] == key || e.key.as_deref() == Some(key))
            .map(|(id, _)| id.clone())
            .collect();
        for id in retired {
            self.timeline.forget(&id);
            self.desktop.forget(&id);
            self.queued.remove(&id);
            // Filtering an existing managed process must not kill its work.
            // Interactive child hooks instead fall through to the host.
            if let Some(e) = self
                .items
                .get_mut(&id)
                .filter(|e| e.sender.is_some() && e.row["liveHook"] != true)
            {
                e.row["hiddenChild"] = json!(true);
            } else {
                self.items.remove(&id);
            }
            self.changed();
        }
    }

    pub(super) fn visible(&self, id: &str) -> bool {
        let rows = self.shown();
        let Some(e) = rows.get(id) else { return false };
        let source = e.identity();
        let rank = e.priority();
        !self.hidden(&e.row)
            && !rows.values().any(|other| {
                other.identity() == source && other.priority() < rank && !self.hidden(&other.row)
            })
    }

    pub(super) fn cards(&self) -> Vec<Value> {
        let mut groups = HashMap::with_capacity(self.shown().len());
        let mut cards: Vec<&Entry> = Vec::with_capacity(self.shown().len());
        let mut shadows = Vec::new();
        for entry in self.shown().values().filter(|e| !self.hidden(&e.row)) {
            match groups.entry(entry.identity()) {
                Slot::Vacant(slot) => {
                    slot.insert(cards.len());
                    cards.push(entry);
                }
                Slot::Occupied(slot) => {
                    let idx = *slot.get();
                    let secondary = if entry.priority() < cards[idx].priority() {
                        std::mem::replace(&mut cards[idx], entry)
                    } else {
                        entry
                    };
                    shadows.push((idx, secondary));
                }
            }
        }
        let mut cards: Vec<_> = cards.into_iter().map(|e| e.row.clone()).collect();
        for (idx, e) in shadows {
            let r = &mut cards[idx];
            let other = &e.row;
            if r["agyOrigin"] == "conflict" || other["agyOrigin"] == "conflict" {
                continue;
            }
            if let Some(at) = other["hookAt"].as_u64() {
                // A log may already have announced this same completion.
                if other["inputSignal"] == true
                    && !waiting(r)
                    && r["liveHook"] != true
                    && text(r, "cwd") == text(other, "cwd")
                    && at > r["updated"].as_u64().unwrap_or(0)
                {
                    for field in ["inputSignal", "summary", "queueOrder"] {
                        r[field] = other[field].clone();
                    }
                } else if status(other) == "done"
                    && at > r["updated"].as_u64().unwrap_or(0).saturating_add(2)
                {
                    r["liveHook"] = json!(true);
                    r["hookAt"] = json!(at);
                }
            }
            if text(r, "cwd").is_empty() || r["cwd"] != other["cwd"] || other["liveHook"] == true {
                continue;
            }
            if e.key.is_some() {
                // Live requests often omit the title and the last user message.
                for k in ["title", "lastUser"] {
                    if text(r, k).is_empty() && !text(other, k).is_empty() {
                        r[k] = other[k].clone();
                    }
                }
            }
            // Preserve the best counters, never add a transcript to its live mirror.
            if other["tokens"].as_u64() > r["tokens"].as_u64() {
                r["tokens"] = other["tokens"].clone();
            }
            if other["costUsd"].as_f64() > r["costUsd"].as_f64() {
                r["costUsd"] = other["costUsd"].clone();
            }
            for (q, at, reset) in crate::usage::WINDOWS {
                if other[q].as_i64().is_some_and(|v| v >= 0)
                    && (r[q].as_i64().is_none_or(|v| v < 0) || other[at].as_u64() > r[at].as_u64())
                {
                    for k in [q, at, reset] {
                        r[k] = other[k].clone();
                    }
                }
            }
        }
        cards
    }

    pub(super) fn dismiss_card(&mut self, id: &str) -> Result<(), String> {
        let current = self.shown().get(id).ok_or("会话已结束")?;
        let mut remove = vec![];
        for (key, e) in self.shown() {
            if e.identity() != current.identity() {
                continue;
            }
            if updatable(&e.row)
                || original::busy(&e.row)
                || self.queued.contains_key(key)
                || self.desktop.pending(key)
                || (key != id && e.sender.is_some())
            {
                return Err("请先完成或拒绝当前请求".into());
            }
            remove.push(key.clone());
        }
        for id in remove {
            if let Some(e) = self.visible_mut().remove(&id) {
                self.timeline.forget(&id);
                if !self.testing
                    && (e.key.is_some() || e.row["liveHook"] != true || e.row["hookAt"].is_u64())
                {
                    self.desktop.dismiss(&id, &e.row);
                }
            }
        }
        self.changed();
        Ok(())
    }

    fn notice_card(&mut self, agent: &str, cwd: &str, project: &str, event: &Value) {
        if event["watchBound"] == true && self.watch.is_none() {
            return;
        }
        if self.testing
            || self.stopping
            || self.hidden(event)
            || text(event, "sourceId").is_empty()
            || event["liveHook"] != true
            || !(matches!(status(event), "done" | "error" | "stale")
                || (status(event) == "running" && text(event,"sourceId").starts_with("hooks-")))
        {
            return;
        }
        let at = now();
        let key = text(event, "sourceId");
        if self.desktop.suppressed(key, &json!({"updated":at})) {
            return;
        }
        let old = self.items.iter().find(|(_, e)| {
            e.sender.is_none()
                && (e.key.is_none() || e.key.as_deref() == Some(key))
                && e.row["agent"] == agent
                && e.row["sourceId"] == event["sourceId"]
                && e.row["hookAt"].is_u64()
        });
        let id = if let Some((id, e)) = old {
            if e.row["cwd"] == cwd
                && e.row["summary"] == event["summary"]
                && e.row["status"] == event["status"]
                && at.saturating_sub(e.row["hookAt"].as_u64().unwrap()) <= 2
            {
                return;
            }
            id.clone()
        } else {
            if key.starts_with("hooks-") && self.watch.is_some() && crate::acp::native::supports(agent) {
                self.prune(true, 148);
            } else {
                self.prune(false, 47);
            }
            self.token()
        };
        let mut row = empty(&id);
        merge(
            &mut row,
            &json!({"agent":agent,"cwd":cwd,"project":project,"updated":at}),
            String::new(),
            true,
        );
        merge(&mut row, event, String::new(), true);
        row["hookAt"] = json!(at);
        // Hooks are still one-way. A fresh Stop is a candidate for a
        // separate, user-initiated ACP connection, never a hook response.
        let observed = key.starts_with("hooks-") && self.watch.is_some()
            && crate::acp::native::supports(agent);
        if observed && status(event) == "done" && event["sessionId"].is_string() {
            row["nativeRevision"] = json!(self.token());
            if route(&row) == "resume" {
                set_route(&mut row, "resume", self.token());
                row["detail"] = json!("");
                row["summary"] = json!("本轮已停止，发送时核对原会话");
            }
        }
        if event["inputSignal"] == true && status(event) == "stale" {
            // A typed prompt from a read-only hook is a notice, not a
            // response channel. The underlying card remains dismissible.
            self.seq += 1;
            row["inputSignal"] = json!(true);
            row["queueOrder"] = json!(self.seq);
        }
        self.timeline.invalidate(&id);
        self.items.insert(
            id,
            Entry {
                row,
                key: observed.then(|| key.to_owned()),
                sender: None,
            },
        );
        self.changed();
    }
}

/// Publish a read-only hook in one change. No temporary connection or writer
/// is created, so a Stop can never claim an existing session or reset its route.
pub(crate) fn notify(agent: &str, cwd: &str, project: &str, event: Value) {
    mutate(|h| h.notice_card(agent, cwd, project, &event));
}

#[cfg(test)]
mod tests;
