//! Display a local echo until the original transcript catches up. These
//! records are never used for delivery, approval, or constructing context.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Default)]
pub(super) struct Outgoing {
    source: String,
    cwd: String,
    previous: Vec<u64>,
    pending: VecDeque<(String, Value)>,
}

fn signatures(page: &[Value]) -> Vec<u64> {
    page.iter()
        .map(|m| {
            let mut h = DefaultHasher::new();
            (&m["role"], &m["text"], &m["at"]).hash(&mut h);
            h.finish()
        })
        .collect()
}

// Find the trailing window of the old page within the new one. A larger
// page can prepend older history. Prefer a full match, then the longest
// remaining suffix after the fixed-size window scrolls.
fn first_new(previous: &[u64], next: &[u64]) -> Option<usize> {
    if previous.is_empty() {
        return None;
    }
    if next.ends_with(previous) || previous.ends_with(next) {
        return Some(next.len());
    }
    if let Some(start) = next.windows(previous.len()).position(|s| s == previous) {
        return Some(start + previous.len());
    }
    (1..=previous.len().min(next.len()))
        .rev()
        .find(|&n| next.starts_with(&previous[previous.len() - n..]))
}

impl Outgoing {
    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
    pub(super) fn key(&self) -> &str {
        &self.source
    }
    pub(super) fn matches(&self, row: &Value) -> bool {
        row["sourceId"] == self.source
            && row["cwd"] == self.cwd
            && !waiting(row)
            && row["agyOrigin"] != "conflict"
    }
    pub(super) fn append(&self, row: &mut Value, messages: &mut Vec<Value>) {
        if !self.matches(row) {
            return;
        }
        if let Some((_, last)) = self.pending.back() {
            row["lastUser"] = json!(short(last["text"].as_str().unwrap_or_default(), 250));
        }
        messages.extend(self.pending.iter().map(|(_, m)| m.clone()));
    }

    // An old identical "继续" does not acknowledge a fresh send, even when
    // the timestamps have only one-second precision. Consume each echo once.
    pub(super) fn sync(&mut self, page: &[Value]) {
        if page.is_empty() {
            return;
        }
        let next = signatures(page);
        let boundary = first_new(&self.previous, &next);
        for m in &page[boundary.unwrap_or_default()..] {
            if m["role"] != "user" {
                continue;
            }
            let at = m["at"].as_u64().unwrap_or_default();
            if let Some(i) = self.pending.iter().position(|(_, p)| {
                m["text"] == p["text"]
                    && (boundary.is_some() || at == 0 || at >= p["at"].as_u64().unwrap_or_default())
            }) {
                self.pending.remove(i);
            }
        }
        self.previous = next;
    }
}

impl State {
    pub(in crate::bridge) fn echo(&mut self, id: &str, row: &Value, token: &str, body: &str) {
        let Some(m) = message("user", body, now()) else {
            return;
        };
        let Some(source) = row["sourceId"].as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        let Some(cwd) = row["cwd"].as_str() else {
            return;
        };
        let pending = self.outgoing.entry(id.to_owned()).or_default();
        if !pending.matches(row) {
            *pending = Outgoing {
                source: source.to_owned(),
                cwd: cwd.to_owned(),
                previous: self
                    .focus
                    .as_ref()
                    .filter(|f| f.id == id)
                    .map(|f| signatures(&f.page.messages))
                    .unwrap_or_default(),
                pending: VecDeque::new(),
            };
        }
        if pending.pending.len() >= 16 {
            pending.pending.pop_front();
        }
        pending.pending.push_back((token.to_owned(), m));
    }

    pub(in crate::bridge) fn rollback(&mut self, id: &str, token: &str) {
        if let Some(out) = self.outgoing.get_mut(id) {
            out.pending.retain(|(request, _)| request != token);
            if out.pending.is_empty() {
                self.outgoing.remove(id);
            }
        }
    }
    pub(in crate::bridge) fn clear_outgoing(&mut self) {
        self.outgoing.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn user(t: &str) -> Value {
        message("user", t, 15).unwrap()
    }
    #[test]
    fn repeated_text_and_backfill_match_only_new_occurrences() {
        let hi = user("你好");
        let answer = message("assistant", "早上好", 15).unwrap();
        let mut old = vec![hi.clone(), answer.clone()];
        let mut out = Outgoing {
            previous: signatures(&old),
            ..Default::default()
        };
        for id in ["first", "second"] {
            out.pending.push_back((id.into(), hi.clone()));
        }
        out.sync(&old);
        old.insert(0, user("更早"));
        out.sync(&old);
        assert_eq!(out.pending.len(), 2);
        out.sync(&[hi.clone(), answer.clone(), hi.clone()]);
        assert_eq!(out.pending.front().unwrap().0, "second");
        out.sync(&[hi.clone(), answer.clone(), hi.clone()]);
        assert_eq!(out.pending.len(), 1);
        out.sync(&[answer, hi.clone(), hi]);
        assert!(out.pending.is_empty());
    }
    #[test]
    fn failure_removes_only_its_request_and_never_leaks_across_sessions() {
        let row = json!({"id":"a","sourceId":"codex:one","cwd":"workspace"});
        let mut s = State::default();
        s.select("a", 32);
        s.echo("a", &row, "one", "已发");
        s.echo("a", &row, "two", "未发");
        s.rollback("a", "two");
        let mut v = json!({"sessions":[row]});
        s.decorate(&mut v);
        assert_eq!(v["sessions"][0]["history"][0]["text"], "已发");
        assert_eq!(v["sessions"][0]["history"].as_array().unwrap().len(), 1);
        v["sessions"][0]["sourceId"] = json!("codex:two");
        s.decorate(&mut v);
        assert_eq!(v["sessions"][0]["history"], json!([]));
    }
}
