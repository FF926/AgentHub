//! Grouped inbox. Fixed-height rows keep the scroll surface and all nested
//! targets stable across refreshes and changes in the selected group mode.
use super::*;

impl App {
    pub(super) fn quota_popover(&self, f: &mut Frame, area: Area, name: &str, now: u64) {
        let Area(x, y, w, h) = area;
        let data = provider(&self.snapshot, name);
        let state = attention::agent_raw_state(&self.snapshot, &self.alerts, name);
        let mut items = filtered(&self.snapshot, 0);
        items.retain(|row| row["agent"] == name);
        let ink = state.palette().hex | RESOLVED;
        let (fg, bg, bd) = status_chip_style(ink);
        f.logo(Area(x + 17, y + 11, 24, 24), name, false);
        f.text(Area(x + 50, y + 9, w - 165, 28), name, -15, WHITE);
        let label = match state {
            attention::AgentState::Idle if !items.is_empty() => "空闲",
            attention::AgentState::Unread => "未读回复",
            _ => state.palette().label,
        };
        if state == attention::AgentState::Running {
            running_chip(f, Area(x + w - 52, y + 12, 34, 22), ink);
        } else {
            let chip = Area(x + w - 97, y + 12, 79, 22);
            f.card(chip, 11, bg, bd);
            f.center(chip, label, -12, fg);
        }
        let desc = match items.as_slice() {
            [] => provider_hint(data, self.watching()).to_owned(),
            [row] => list_line(headline(row)),
            rows => format!("{} 个会话  ·  点击图标查看会话列表", rows.len()),
        };
        f.text(Area(x + 18, y + 38, w - 36, 20), desc, 12, FAINT);
        let buckets = [reading(data, false, now), reading(data, true, now)];
        if buckets == [None, None] {
            let hint = usage_detail(data, now)
                .lines()
                .next()
                .unwrap_or("尚无配额读数");
            f.text(Area(x + 18, y + 70, w - 36, 24), hint, 13, WHITE);
            let tokens = n(data, "tokens");
            let info = if tokens > 0 {
                format!("累计 {} Tokens", token_text(tokens))
            } else {
                "点击查看用量与接入".into()
            };
            f.text(Area(x + 18, y + 103, w - 36, 28), info, 12, SKY_FG);
        } else {
            for (i, value) in buckets.into_iter().enumerate() {
                let top = y + 61 + i as i32 * 44;
                let weekly = i == 1;
                let color = reading_color(value);
                let reset = n(data, if weekly { "weeklyResetAt" } else { "resetAt" });
                f.text(Area(x + 18, top, 82, 24), period(data, weekly), -12, WHITE);
                let remaining =
                    value.map_or_else(|| "无读数".into(), |r| format!("剩余 {}", r.compact()));
                f.text(Area(x + 102, top, 93, 24), remaining, -12, color);
                if value.is_some() {
                    f.text(
                        Area(x + 199, top, w - 215, 24),
                        until(reset, now),
                        11,
                        FAINT,
                    );
                }
                if let Some(Reading::Percent(p)) = value {
                    let width = w - 36;
                    f.fill(Area(x + 18, top + 28, width, 5), 2, THUMB);
                    if p > 0 {
                        f.fill(
                            Area(x + 18, top + 28, (p * width / 100).max(3), 5),
                            2,
                            color,
                        );
                    }
                }
            }
        }
        f.hit(Area(x + 5, y + 2, w - 10, h - 5), Cmd::Usage);
    }

    pub(super) fn inbox_header(&self, f: &mut Frame, x: i32, y: i32, counts: [usize; 3]) {
        let top = y + 9;
        f.text(Area(x + 18, top, 46, 32), "会话", -18, WHITE);
        if let Some(name) = self.scope {
            let chip = Area(x + 66, top + 3, 116, 26);
            f.card(chip, 13, SKY_BG, SKY_BD);
            f.center(Area(x + 72, top + 3, 87, 26), name, -12, SKY_FG);
            f.glyph(Area(x + 161, top + 10, 12, 12), "close", SKY_FG);
            f.hit(Area(x + 64, top, 120, 32), Cmd::AllAgents);
        } else {
            f.text(
                Area(x + 65, top + 1, 110, 31),
                format!("{} 个会话", counts[0]),
                12,
                MUTED,
            );
        }
        f.fill(Area(x + 195, top + 1, 165, 30), 9, INPUT);
        for (offset, w, mode, label) in [
            (197, 88, GroupMode::Agent, "按智能体"),
            (285, 73, GroupMode::Status, "按状态"),
        ] {
            let a = Area(x + offset, top + 2, w, 28);
            let selected = self.grouping == mode;
            if selected {
                f.fill(a, 8, THUMB);
            }
            f.center(
                a,
                label,
                if selected { -12 } else { 12 },
                if selected { WHITE } else { FAINT },
            );
            f.hit(Area(a.0, top, w, 32), Cmd::Group(mode));
        }

        let top = y + HEAD + 1;
        // Keep the filter hit areas full-height. Only the current filter has an underline.
        let mut left = x + 10;
        for (i, label, w) in [(1, "待处理", 87), (2, "活跃", 87), (0, "全部", 72)] {
            let selected = self.tab == i as u8;
            let count = counts[i];
            let caption = match count {
                0 => String::new(),
                1000.. => "999+".into(),
                n => n.to_string(),
            };
            let number_w = if count == 0 { 0 } else { 5 + caption.len() as i32 * 7 };
            let label_w = if i == 1 { 42 } else { 28 };
            let start = left + (w - label_w - number_w) / 2;
            f.center(Area(start, top, label_w, 29), label,
                if selected { -14 } else { 14 }, if selected { WHITE } else { FAINT });
            if count > 0 {
                let tint = if i == 1 { WARN_FG } else if selected { SKY_FG } else { MUTED };
                f.center(Area(start + label_w + 2, top + 1, number_w, 28), caption, -12, tint);
            }
            if selected {
                f.fill(Area(start + 2, top + 30, label_w + number_w - 4, 2), 1, SKY);
            }
            f.hit(Area(left, top, w, 32), Cmd::Tab(i as u8));
            left += w;
        }
        let active = self.searching_tasks();
        let search = Area(x + 261, top, W - 275 - if active { 43 } else { 0 }, 32);
        f.fill(search, 9, INPUT);
        f.glyph(Area(search.0 + 10, top + 8, 16, 16), "search", if active { SKY_FG } else { FAINT });
        if let Some(query) = &self.task_query {
            let trailing = if query.is_empty() { 8 } else { 32 };
            f.input = Some(Area(search.0 + 32, top + 6, search.2 - 32 - trailing, 21));
            if !query.is_empty() {
                let end = search.0 + search.2;
                f.glyph(Area(end - 23, top + 9, 14, 14), "close", FAINT);
                f.hit(Area(end - 32, top, 32, 32), Cmd::ClearTaskSearch);
            }
            let cancel = Area(x + W - 53, top, 43, 32);
            f.center(cancel, "取消", 13, FAINT);
            f.hit(cancel, Cmd::EndTaskSearch);
        } else {
            f.text(Area(search.0 + 32, top, 103, 32), "搜索会话", 13, FAINT);
            f.center(Area(x + W - 68, top, 46, 32), "Ctrl F", 11, MUTED);
            f.hit(search, Cmd::TaskSearch);
        }
    }

    fn section_title(&self, f: &mut Frame, top: i32, label: &str, count: usize, now: u64) {
        f.text(
            Area(17, top, 225, 22),
            format!("{label}  ·  {count}"),
            -13,
            FAINT,
        );
        if self.grouping == GroupMode::Agent {
            let v = provider(&self.snapshot, label);
            let (week, value) = meter_reading(reading(v, false, now), reading(v, true, now));
            if let Some(amount) = value {
                let ink = reading_color(value);
                f.text(Area(252, top, 91, 22), period(v, week), 11, MUTED);
                if let Reading::Percent(p) = amount {
                    f.fill(Area(337, top + 9, 75, 4), 2, THUMB);
                    if p > 0 {
                        f.fill(Area(337, top + 9, (75 * p / 100).max(3), 4), 2, ink);
                    }
                }
                f.center(Area(415, top, 51, 22), amount.compact(), -12, ink);
            }
        }
    }

    pub(super) fn list_items(&self, f: &mut Frame, rows: &[&Value], first: usize) {
        let now = std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_secs();
        let group = |idx: usize| self.alerts.group_label(self.grouping, rows[idx]);
        for (i, &t) in rows
            .iter()
            .skip(first)
            .take(scroll::VISIBLE + 1)
            .enumerate()
        {
            let top = i as i32 * ROW;
            let idx = first + i;
            let label = group(idx);
            let section = idx == 0 || group(idx - 1) != label;
            if section {
                let count = rows
                    .iter()
                    .filter(|r| self.alerts.group_label(self.grouping, r) == label)
                    .count();
                self.section_title(f, top, label, count, now);
            }
            let key = target(t);
            let agent = s(t, "agent");
            let project = s(t, "project").trim();
            let title = headline(t);
            let user = s(t, "lastUser").trim();
            let heading = if !user.is_empty() && (title == agent || title == project) {
                user
            } else {
                title
            };
            let summary = task_summary(t).trim();
            let assistant = s(t, "lastAssistant").trim();
            let summary = if !assistant.is_empty()
                && !summary.is_empty()
                && assistant.trim_start_matches(['#', '*', ' ', '\t', '\r', '\n']) == summary
            {
                assistant
            } else {
                summary
            };
            let preview = if !summary.is_empty() && summary != heading {
                summary
            } else if user != heading {
                user
            } else {
                ""
            };
            let state = attention::display_state(t, &self.alerts);
            let unread = state == attention::AgentState::Unread;
            let ink = state.palette().hex | RESOLVED;
            let caption = match card_action(t) {
                action @ ("已排队" | "发送中" | "连接中") => action,
                _ if unread => "未读回复",
                _ => status(t).0,
            };
            let offset = if section { 23 } else { 4 };
            let body = Area(13, top + offset, W - 28, ROW - offset - 3);
            let border = if pending(t) || unread {
                mix(TILE, ink, 0.32)
            } else {
                BORDER_1
            };
            f.card(body, 13, TILE, border);
            let y = body.1 + if section { 5 } else { 12 };
            let ring = Area(25, y + 4, 34, 34);
            f.slot_ring(
                ring,
                "",
                SlotOptics {
                    state,
                    percent: None,
                    phase_s: 0.38,
                    done_s: 0.1,
                },
            );
            f.logo(Area(ring.0 + 6, ring.1 + 6, 22, 22), agent, true);
            if unread {
                f.fill(Area(50, y + 31, 8, 8), 4, ink);
            }
            let left = 71;
            let wave = state == attention::AgentState::Running && caption == state.palette().label;
            let w = if wave { 34 } else { (caption.chars().count() as i32 * 12 + 25).max(53) };
            let pill = Area(W - 27 - w, y + 2, w, 20);
            if wave {
                running_chip(f, pill, ink);
            } else {
                let (fg, bg, bd) = status_chip_style(ink);
                f.card(pill, 10, bg, bd);
                f.fill(Area(pill.0 + 8, y + 10, 5, 5), 2, ink);
                f.text(Area(pill.0 + 18, y + 2, w - 20, 20), caption, -11, fg);
            }
            f.text(
                Area(left, y, pill.0 - left - 9, 23),
                list_line(heading),
                -15,
                WHITE,
            );
            let warning = matches!(s(t, "delivery"), "rejected" | "unknown");
            f.text(
                Area(left, y + 23, W - left - 29, 22),
                list_line(preview),
                13,
                if warning {
                    WARN_FG
                } else {
                    0xbfc1c8 | RESOLVED
                },
            );
            f.hit(Area(7, top, W - 16, ROW), Cmd::Open(key.clone()));
            let base = top + ROW - if section { 31 } else { 37 };
            let draft = t["delivery"] != "pending" && self.drafts.contains_key(&Page::Detail(key));
            let mut context = vec![age(t)];
            if draft {
                context.push("草稿".into());
            }
            if self.grouping == GroupMode::Status || !section {
                context.push(agent.into());
            }
            if !project.is_empty()
                && project != agent
                && project != heading
                && !project.eq_ignore_ascii_case("new-chat")
            {
                context.push(project.into());
            }
            context.retain(|v| !v.is_empty());
            let linked = !self.demo() && origin_control(f, Area(361, base - 3, 100, 28), t);
            let mut end = if linked { 354 } else { 455 };
            if let Some(p) = island_progress(t) {
                let number = show_badge(&self.snapshot);
                let start = end - if number { 104 } else { 66 };
                f.fill(Area(start, base + 9, 66, 4), 2, THUMB);
                if p > 0 {
                    f.fill(Area(start, base + 9, (66 * p / 100).max(3), 4), 2, ink);
                }
                if number {
                    f.text(Area(start + 72, base, 33, 21), format!("{p}%"), 11, FAINT);
                }
                end = start - 10;
            }
            f.text(
                Area(left, base, end - left, 21),
                context.join("  ·  "),
                12,
                if draft { SKY_FG } else { MUTED },
            );
        }
    }
}
