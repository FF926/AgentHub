//! Grouped inbox. Fixed-height rows keep the scroll surface and all nested
//! targets stable across refreshes and changes in the selected group mode.
use super::*;

impl App {
    pub(super) fn inbox_header(&self, f: &mut Frame, x: i32, y: i32, counts: [usize; 3]) {
        let width = f.panel.unwrap().2;
        let wide = width == LIST_WIDTH;
        let top = y + 10;
        let title = Area(x + 18, top, if wide { 85 } else { 120 }, 30);
        if let Some(name) = self.scope {
            f.card(title, 9, THUMB, BORDER_2);
            f.center(Area(title.0 + 4, top, title.2 - 24, 30), name, -12, WHITE);
            f.glyph(Area(title.0 + title.2 - 18, top + 9, 12, 12), "close", WHITE);
            f.hit(title, Cmd::AllAgents);
        } else {
            f.text(title, "会话列表", -16, WHITE);
        }

        // Keep the hit target slightly taller than the visible 28-point control.
        let tabs = if wide { x + 110 } else { x + 16 };
        let tab_y = if wide { top } else { y + HEAD };
        f.card(Area(tabs, tab_y + 1, 177, 28), 9, TILE, BORDER_1);
        let mut left = tabs + 2;
        for (i, label, w) in [(1, "待处理", 55), (2, "活跃", 43), (0, "全部", 75)] {
            let selected = self.tab == i;
            let area = Area(left, tab_y + 3, w, 24);
            f.segment(area, selected);
            let caption = if i == 0 {
                if counts[0] > 999 { "全部 (999+)".into() } else { format!("全部 ({})", counts[0]) }
            } else { label.to_owned() };
            f.center(area, caption, -13, if selected { WHITE } else { FAINT });
            f.hit(Area(left, tab_y - 1, w, 32), Cmd::Tab(i));
            left += w;
        }
        let group = if wide { x + 295 } else { x + 146 };
        f.card(Area(group, top + 1, 150, 28), 9, TILE, BORDER_1);
        for (offset, mode, label) in [
            (2, GroupMode::Agent, "按智能体"), (75, GroupMode::Status, "状态优先"),
        ] {
            let a = Area(group + offset, top + 3, 73, 24);
            let selected = self.grouping == mode;
            f.segment(a, selected);
            f.center(a, label, -13, if selected { WHITE } else { FAINT });
            f.hit(Area(a.0, top - 1, 73, 32), Cmd::Group(mode));
        }

        let right = x + width - 16;
        let fold = Area(right - if wide { 72 } else { 51 }, top + 1, if wide { 72 } else { 51 }, 28);
        f.card(fold, 9, BTN, BORDER_1);
        if wide {
            f.text(Area(fold.0 + 10, fold.1, 30, 28), "收起", -13, WHITE);
            f.card(Area(fold.0 + 40, top + 7, 25, 16), 4, THUMB, BORDER_2);
            f.center(Area(fold.0 + 40, top + 7, 25, 16), "ESC", -10, FAINT);
        } else {
            f.center(fold, "收起", -13, WHITE);
        }
        f.hit(fold, Cmd::Fold);
        let pin_x = fold.0 - 37;
        tool(f, pin_x, top - 1, "pin", if self.pinned { SKY_FG } else { FAINT }, Cmd::Pin);
        let new_x = if self.demo() { pin_x } else { pin_x - 76 };
        if !self.demo() {
            let new = Area(new_x, top + 1, 72, 28);
            f.card(new, 9, 0x0a84ff | RESOLVED, 0x389bff | RESOLVED);
            f.glyph(Area(new_x + 7, top + 8, 14, 14), "plus", ON_PRIMARY);
            f.text(Area(new_x + 25, top + 1, 43, 28), "新任务", -13, ON_PRIMARY);
            f.hit(new, Cmd::New);
        }

        let active = self.searching_tasks();
        let end = if wide { new_x - 8 } else { right };
        let start = if wide { (end - 196).max(x + 454) } else { x + 202 };
        let search = Area(start, tab_y + 1, end - start - if active { 40 } else { 0 }, 28);
        f.card(search, 9, if active { INPUT } else { TILE }, if active { SKY } else { BORDER_1 });
        f.glyph(Area(start + 8, tab_y + 8, 14, 14), "search", if active { SKY_FG } else { FAINT });
        if let Some(query) = &self.task_query {
            let trailing = if query.is_empty() { 6 } else { 28 };
            f.input = Some(Area(start + 27, tab_y + 5, search.2 - 27 - trailing, 20));
            if !query.is_empty() {
                let stop = start + search.2;
                f.glyph(Area(stop - 21, tab_y + 9, 12, 12), "close", FAINT);
                f.hit(Area(stop - 28, tab_y, 28, 30), Cmd::ClearTaskSearch);
            }
            let cancel = Area(end - 38, tab_y, 38, 30);
            f.center(cancel, "取消", 13, FAINT);
            f.hit(cancel, Cmd::EndTaskSearch);
        } else {
            f.text(Area(start + 27, tab_y, search.2 - 35, 30), "搜索会话或工作区…", 13, FAINT);
            if search.2 > 184 { f.center(Area(end - 47, tab_y, 40, 30), "Ctrl F", 11, MUTED); }
            f.hit(search, Cmd::TaskSearch);
        }
    }

    fn section_title(&self, f: &mut Frame, top: i32, label: &str, count: usize, now: u64) {
        let agent = self.grouping == GroupMode::Agent;
        let start = if agent { 48 } else { 25 };
        if agent { f.logo(Area(25, top + 9, 16, 16), label, false); }
        let name_width = taskbar::text_width(f.dpi, label, -14).min(177) + 3;
        f.text(Area(start, top, name_width, 33), label, -14, WHITE);
        f.text(Area(start + name_width + 5, top, 84, 33), format!("{count} 个会话"), 12, MUTED);
        if agent {
            let v = provider(&self.snapshot, label);
            let (week, value) = meter_reading(reading(v, false, now), reading(v, true, now));
            if let Some(amount) = value {
                let ink = reading_color(value);
                let cycle = match period(v, week) { "5 小时" => "5h", cycle => cycle };
                let caption = format!("{cycle}  剩余  {}", amount.compact());
                let bar = f.width - 83;
                let w = (taskbar::text_width(f.dpi, &caption, 12) + 3).min(145);
                f.text(Area(bar - 8 - w, top, w, 33), caption, 12, ink);
                if let Reading::Percent(p) = amount {
                    f.fill(Area(bar, top + 15, 55, 4), 2, THUMB);
                    if p > 0 { f.fill(Area(bar, top + 15, (55 * p / 100).max(3), 4), 2, ink); }
                }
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
            let ink = if state == attention::AgentState::Idle && live_activity(t).is_some() {
                SKY_FG
            } else {
                state.palette().hex | RESOLVED
            };
            let caption = match card_action(t) {
                action @ ("已排队" | "发送中" | "连接中") => action,
                _ if unread => "未读回复",
                _ => status(t).0,
            };
            let width = f.width;
            let wide = width == LIST_WIDTH;
            let inset = if wide { 22 } else { 14 };
            let offset = if section { 33 } else { 5 };
            let body = Area(inset, top + offset, width - 2 * inset - 2, ROW - offset - 4);
            f.card(body, 12, TILE, BORDER_1);
            let middle = body.1 + body.3 / 2;
            let ring = Area(inset + 14, middle - 17, 34, 34);
            f.slot_ring(ring, "", SlotOptics { state, percent: None, phase_s: 0.38, done_s: 0.1 });
            f.logo(ring.slot_logo(state), agent, true);
            if unread || pending(t) {
                let mark = ring.0 + ring.2 - 10;
                f.fill(Area(mark - 2, middle + 6, 16, 16), 8, BASE);
                f.fill(Area(mark, middle + 8, 12, 12), 6, ink);
                if show_badge(&self.snapshot) {
                    f.center(Area(mark, middle + 8, 12, 12), "1", -10, BASE);
                }
            }
            let left = inset + 61;
            let wave = state == attention::AgentState::Running && caption == state.palette().label;
            let w = if state == attention::AgentState::Done && caption == state.palette().label {
                0
            } else if wave { 34 } else { (caption.chars().count() as i32 * 12 + 24).max(53) };
            let end = body.0 + body.2 - 12;
            f.glyph(Area(end - 14, middle - 7, 14, 14), "right", MUTED);
            let pill = Area(end - 23 - w, middle - 10, w, 20);
            if wave {
                running_chip(f, pill, ink);
            } else if w > 0 {
                let (fg, bg, bd) = status_chip_style(ink);
                f.card(pill, 9, bg, bd);
                f.fill(Area(pill.0 + 8, middle - 2, 5, 5), 2, ink);
                f.text(Area(pill.0 + 18, middle - 10, w - 20, 20), caption, -12, fg);
            }

            f.hit(Area(7, top, width - 16, ROW), Cmd::Open(key.clone()));
            let linked = !self.demo() && origin_control(f, Area(pill.0 - 106, middle - 15, 96, 30), t);
            let limit = pill.0 - if linked { 114 } else { 12 };
            let progress = island_progress(t);
            let y = middle - if progress.is_some() { 24 } else { 21 };
            let draft = t["delivery"] != "pending" && self.drafts.contains_key(&Page::Detail(key));
            let project = if draft {
                "草稿"
            } else if !project.is_empty() && project != agent && project != heading
                && !project.eq_ignore_ascii_case("new-chat") {
                project
            } else if self.grouping == GroupMode::Status || !section {
                agent
            } else { "" };
            let tag_w = if project.is_empty() || limit - left < 139 { 0 } else {
                (taskbar::text_width(f.dpi, project, 12) + 16).min(if wide { 168 } else { 82 })
            };
            let steps = show_badge(&self.snapshot) && progress.is_some() && limit - left - tag_w > 240;
            let title_w = (limit - left - tag_w - 8 - if steps { 84 } else { 0 }).max(30);
            let line = list_line(heading);
            let used = (taskbar::text_width(f.dpi, &line, -15) + 3).min(title_w);
            f.text(Area(left, y, title_w, 21), line, -15, WHITE);
            let tag = left + used + 6;
            if tag_w > 0 {
                f.fill(Area(tag, y + 2, tag_w, 17), 5, THUMB);
                f.center(Area(tag + 3, y + 2, tag_w - 6, 17), project, 12, if draft { SKY_FG } else { FAINT });
            }
            let warning = matches!(s(t, "delivery"), "rejected" | "unknown");
            f.text(Area(left, y + 21, limit - left, 19), list_line(preview), 13,
                if warning { WARN_FG } else { FAINT });
            if let Some(p) = progress {
                let bar = (limit - left).min(160);
                f.fill(Area(left, y + 43, bar, 3), 1, THUMB);
                if p > 0 { f.fill(Area(left, y + 43, (bar * p / 100).max(2), 3), 1, ink); }
                if steps {
                    let total = n(t, "total");
                    let detail = if total > 0 { format!("步骤  {}/{total}", n(t, "step")) } else { format!("{p}%") };
                    f.text(Area(tag + tag_w + 12, y, 72, 21), detail, 12, ink);
                }
            }
        }
    }
}
