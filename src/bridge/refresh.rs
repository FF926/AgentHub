//! One short-lived worker per refresh cycle. Manual clicks have priority
//! over queued background reads but never start a second copy of a query.
use super::{inspect, mutate, thread, Value, QUERY};
use std::collections::VecDeque;

const ORDER: [&str; 4] = ["ZCode", "Antigravity", "Codex", "Claude Code"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Request {
    Background,
    All,
    One(&'static str),
}
impl Request {
    pub(super) fn manual(input: &Value) -> Result<Self, String> {
        match input.get("agent") {
            None => Ok(Self::All),
            Some(value) => ORDER
                .into_iter()
                .find(|agent| value.as_str() == Some(agent))
                .map(Self::One)
                .ok_or_else(|| "请选择受支持的用量来源".into()),
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
struct Job {
    agent: &'static str,
    manual: bool,
}

#[derive(Default)]
pub(super) struct Queue {
    current: Option<Job>,
    pending: VecDeque<Job>,
    manual_all: bool,
}

impl Queue {
    pub(super) fn busy(&self) -> bool {
        self.current.is_some()
    }

    pub(super) fn all(&self) -> bool {
        self.manual_all
    }

    pub(super) fn target(&self) -> &'static str {
        if self.manual_all {
            return "";
        }
        self.current
            .filter(|x| x.manual)
            .or_else(|| self.pending.front().copied().filter(|x| x.manual))
            .map_or("", |j| j.agent)
    }

    // Returns true only to the caller responsible for starting the worker.
    fn schedule(&mut self, request: Request) -> bool {
        if self.manual_all || (self.busy() && request == Request::Background) {
            return false;
        }
        let manual = request != Request::Background;
        self.manual_all = request == Request::All;
        for agent in ORDER {
            if matches!(request, Request::One(who) if who != agent) {
                continue;
            }
            let next = Job { agent, manual };
            if self.current == Some(next) || self.pending.contains(&next) {
                continue;
            }
            // Upgrade a pending cache-only read to the explicit client query.
            // An already running background job may only be reading a cache.
            self.pending.retain(|j| j.agent != agent);
            let i = self.pending.iter().take_while(|j| j.manual).count();
            if manual {
                self.pending.insert(i, next);
            } else {
                self.pending.push_back(next);
            }
        }
        if self.busy() {
            return false;
        }
        self.advance();
        self.busy()
    }

    fn advance(&mut self) {
        self.current = self.pending.pop_front();
        if self.current.is_none() {
            self.manual_all = false;
        }
    }
}

pub(super) fn start(request: Request) -> Result<(), String> {
    let job = mutate(|h| {
        if h.testing || h.stopping || (request == Request::Background && h.watch.is_none()) {
            return None;
        }
        let old = (h.refresh.target(), h.refresh.all());
        if !h.refresh.schedule(request) {
            if (h.refresh.target(), h.refresh.all()) != old {
                h.changed();
            }
            return None;
        }
        h.refresh_id += 1;
        h.changed();
        Some((h.refresh_id, h.refresh.current))
    });
    let Some((id, mut current)) = job else {
        return Ok(());
    };
    if thread::Builder::new().name("agenthub-usage".into()).spawn(move || {
        QUERY.set(id);
        let _ = std::panic::catch_unwind(inspect);
        if super::can_receive() && super::guard().watch.is_some() {
            let plans = crate::usage::subscriptions::read(super::now());
            mutate(|h| {
                if h.refresh_id == id && !h.testing && !h.stopping && h.watch.is_some()
                    && h.inventory.subscriptions != plans {
                    h.inventory.subscriptions = plans;
                    h.changed();
                }
            });
        }
        while let Some(job) = current {
            if !super::can_receive() { return; }
            let result = std::panic::catch_unwind(|| crate::usage::read_account(job.agent,job.manual))
                .unwrap_or_else(|_| serde_json::json!({"usageError":"用量读取中断，请重试","manual":job.manual}));
            // Publish one atomic change, including the final busy -> idle
            // transition. Never write into a new observer or the demo.
            current = mutate(|h| {
                if h.refresh_id != id || h.testing || h.stopping { return None; }
                let old = h.refresh.target();
                let changed = h.store_account(job.agent, result);
                h.refresh.advance();
                if changed || !h.refresh.busy() || old != h.refresh.target() { h.changed(); }
                h.refresh.current
            });
        }
    }).is_err() {
        mutate(|h| {
            if h.refresh_id == id {
                h.refresh = Queue::default();
                h.changed();
            }
        });
        return Err("用量查询无法启动".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_upgrade_cached_reads_and_do_not_repeat_work() {
        let mut q = Queue::default();
        assert!(q.schedule(Request::Background));
        assert_eq!(q.current.unwrap().agent, "ZCode");
        for _ in 0..100 {
            assert!(!q.schedule(Request::One("Antigravity")));
            assert!(!q.schedule(Request::One("ZCode")));
            assert!(!q.schedule(Request::Background));
        }
        assert_eq!(q.target(), "Antigravity");
        assert_eq!(q.pending.len(), 4);
        q.advance();
        assert_eq!(
            q.current,
            Some(Job {
                agent: "Antigravity",
                manual: true
            })
        );
        assert!(!q.schedule(Request::One("Antigravity")));
        assert!(!q.schedule(Request::All));
        assert_eq!(q.target(), "");
        assert_eq!(q.pending.len(), 3);
        while q.busy() {
            assert!(q.current.unwrap().manual);
            assert!(!q.schedule(Request::All));
            q.advance();
        }
        assert!(q.schedule(Request::One("Codex")));
        assert_eq!(q.target(), "Codex");
        assert!(q.pending.is_empty());
        q.advance();
        assert!(!q.busy());
    }

    #[test]
    fn manual_all_is_distinct_from_background_even_if_both_have_no_target() {
        let mut q = Queue::default();
        assert!(q.schedule(Request::Background));
        assert_eq!(q.target(), "");
        assert!(!q.all());
        assert!(!q.schedule(Request::All));
        assert!(q.all());
        assert_eq!(q.target(), "");
        assert_eq!(q.pending.len(), ORDER.len());
        while q.busy() {
            q.advance();
        }
        assert!(!q.all());
    }

    #[test]
    fn invalid_target_never_falls_back_to_refresh_all() {
        use serde_json::json;
        for bad in [
            json!(null),
            json!(123),
            json!(""),
            json!("random"),
            json!(["Codex"]),
        ] {
            assert!(Request::manual(&json!({"agent":bad})).is_err());
        }
        assert_eq!(Request::manual(&json!({})), Ok(Request::All));
        for name in crate::providers::AGENTS {
            assert_eq!(
                Request::manual(&json!({"agent":name})),
                Ok(Request::One(name))
            );
        }
    }
}
