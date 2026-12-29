//! Native prompt view. It has the same Target as the full detail page. All
//! edits and actions stay bound to a particular session AND request nonce.
use super::*;

pub(crate) const GROUP: usize = 4;
const OPTION: i32 = 55;
const GUTTER: i32 = 16;
const FORM_TOP: i32 = 100;
const FORM_FOOT: i32 = 64;

pub(crate) fn previous_prompt(snapshot: &Value, current: &Target) -> Option<Target> {
    let queue = prompt_queue(snapshot);
    let index = queue.iter().position(|key| key == current)?;
    (queue.len() > 1).then(|| queue[(index + queue.len() - 1) % queue.len()].clone())
}

fn question_step(row: &Value) -> Option<(u64, u64)> {
    let (step, total) = (n(row, "questionIndex"), n(row, "questionCount"));
    (row["status"] == "question" && total > 1 && (1..=total).contains(&step))
        .then_some((step, total))
}

fn fixed_height(visible: usize, input: i32, error: i32) -> i32 {
    FORM_TOP + 20 + visible.min(GROUP) as i32 * OPTION + input + FORM_FOOT + error
}

fn option_badge(f: &mut Frame, x: i32, cy: i32, index: usize, selected: bool, accent: u32) {
    let mark = Area(x + 28, cy - 11, 22, 22);
    let radio = Area(x + W - 45, cy - 8, 16, 16);
    if selected {
        f.fill(mark, 7, accent);
        f.fill(radio, 8, accent);
        f.fill(Area(radio.0 + 5, cy - 3, 6, 6), 3, BASE);
    } else {
        f.card(mark, 7, BTN, BORDER_2);
        f.stroke(radio, 8, MUTED);
    }
    f.center(
        mark,
        (index + 1).to_string(),
        -12,
        if selected { BASE } else { FAINT },
    );
}

// Disabled decisions have no hit region. A press that starts while the
// guard is active cannot become a click even if its release arrives later.
fn decision_styled(
    f: &mut Frame,
    area: Area,
    title: &str,
    fg: u32,
    bg: u32,
    border: Option<u32>,
    cmd: Cmd,
    ready: bool,
) {
    if ready {
        if let Some(bd) = border {
            f.outlined_button(area, title, fg, bg, bd, cmd);
        } else {
            f.button(area, title, fg, bg, cmd);
        }
    } else {
        f.card(area, 9, TRACK, BORDER_1);
        f.center(area, title, 13, MUTED);
    }
}

fn prompt_note<'a>(app: &'a App, row: &'a Value) -> &'a str {
    if app.error.is_empty() && matches!(s(row, "nativeOpen"), "rejected" | "unknown") {
        s(row, "nativeHint")
    } else {
        &app.error
    }
}

pub(super) struct Prompt<'a> {
    key: &'a Target,
    row: &'a Value,
    text: String,
    labels: Vec<&'a str>,
    body_height: i32,
    truncated: bool,
    top: usize,
    input_height: i32,
    error_height: i32,
}
impl<'a> Prompt<'a> {
    pub(super) fn new(app: &'a App) -> Option<Self> {
        let Page::Detail(key) = &app.page else {
            return None;
        };
        let row = resolve(&app.snapshot, key)?;
        if !actionable(row) || (app.reading && !history(row).is_empty()) {
            return None;
        }
        let text = prompt_body(row);
        let labels = options(row);
        let top = app.choice_base.min(labels.len().saturating_sub(1)) / GROUP * GROUP;
        // Compact requests fit their contents. Longer requests retain the
        // complete text in the native scrolling control.
        let rows = text
            .lines()
            .map(|line| {
                line.chars()
                    .map(|ch| if ch.is_ascii() { 1 } else { 2 })
                    .sum::<usize>()
                    .div_ceil(52)
                    .max(1)
            })
            .sum::<usize>();
        let (preferred, truncated) = if row["status"] == "approval" {
            ((expanded_text_height(&text) + 16).clamp(108, 214), rows > 8)
        } else {
            (rows.clamp(1, 5) as i32 * 20 + 2, rows > 5)
        };
        let input_height = if can_edit(row) {
            if labels.is_empty() {
                76
            } else {
                58
            }
        } else {
            0
        };
        let error_height = if prompt_note(app, row).is_empty() {
            0
        } else {
            24
        };
        // Reserve every decision and error before sizing the scrollable body.
        // At 4 options plus a free response the full text still fits the
        // native editor, while the last action never extends past the shell.
        let fixed = fixed_height(labels.len() - top, input_height, error_height);
        let body_height = preferred.min(PANEL_MAX - fixed);
        Some(Self {
            key,
            row,
            text,
            labels,
            body_height,
            truncated: truncated || body_height < preferred,
            top,
            input_height,
            error_height,
        })
    }
    pub(super) fn height(&self) -> i32 {
        self.body_height
            + fixed_height(
                self.labels.len() - self.top,
                self.input_height,
                self.error_height,
            )
    }

    pub(super) fn draw(&self, app: &App, f: &mut Frame, x: i32, y: i32) {
        let Self { key, row, .. } = *self;
        let approval = row["status"] == "approval";
        let high_risk = attention::row_agent_state(row) == attention::AgentState::HighRisk;
        let (state, ink, _) = status(row);
        let (t_fg, t_bg, t_bd) = status_chip_style(ink);
        let step = question_step(row);
        let agent = s(row, "agent");
        let queue = prompt_queue(&app.snapshot);
        let top = y + 12;
        tool_btn(f, x + 8, top, "back", WHITE, false, Cmd::Back);
        f.card(Area(x + 44, top + 3, 26, 26), 8, ICON_WELL, BORDER_1);
        f.logo(Area(x + 48, top + 7, 18, 18), agent, true);
        let multiple = queue.len() > 1;
        let actions = x + if multiple { 322 } else { 437 };
        let linked = !app.demo() && origin_control(f, Area(actions - 102, top, 98, 32), row);
        let title_end = actions
            - if linked {
                106
            } else if app.demo() {
                48
            } else {
                6
            };
        let title_width = title_end - x - 77;
        f.text(
            Area(x + 77, top - 5, title_width, 22),
            headline(row),
            -14,
            WHITE,
        );
        let project = s(row, "project").trim();
        let source = if project.is_empty() || project == agent {
            agent.to_owned()
        } else {
            format!("{agent} · {project}")
        };
        f.text(Area(x + 77, top + 17, title_width, 18), source, 11, FAINT);
        if app.demo() {
            f.chip(
                Area(actions - 46, top + 6, 40, 20),
                "演示",
                WARN_FG,
                WARN_BG,
                WARN_BD,
            );
        }
        if multiple {
            let index = queue.iter().position(|k| k == key).unwrap_or(0) + 1;
            f.card(Area(actions, top + 1, 114, 30), 10, TRACK, BORDER_1);
            f.center(
                Area(actions + 29, top, 56, 32),
                format!("{index} / {}", queue.len()),
                -12,
                WHITE,
            );
            for (offset, arrow, cmd) in [
                (0, "‹", Cmd::PreviousPrompt(key.clone())),
                (84, "›", Cmd::NextPrompt(key.clone())),
            ] {
                let button = Area(actions + offset, top, 30, 32);
                f.center(button, arrow, 21, SKY_FG);
                f.hit(button, cmd);
            }
        }
        tool_btn(f, x + 441, top, "down", FAINT, false, Cmd::Fold);

        // Keep identifiers and paths available on demand. A known deadline
        // always gets its own space, even when the question header is long.
        rule(f, x, y + 55);
        let meta = y + 58;
        let identity = Area(x + W - GUTTER - 52, meta + 4, 52, 24);
        let mut right = identity.0 - 6;
        if !history(row).is_empty() {
            right -= 54;
            let history = Area(right, meta + 4, 50, 24);
            f.outlined_button(
                history,
                "历史",
                SKY_FG,
                BTN,
                BORDER_1,
                Cmd::HistoryView(key.clone()),
            );
            right -= 6;
        }
        if let Some(ms) = deadline_left(row, wall_ms()) {
            right -= 96;
            let (fg, bg, bd) = match ms {
                0 => (DENY_FG, DENY_BG, DENY_BD),
                1..=15_000 => (WARN_FG, WARN_BG, WARN_BD),
                _ => (FAINT, NEUTRAL_BG, NEUTRAL_BD),
            };
            let clock = if ms >= 60_000 {
                let sec = ms.div_ceil(1000);
                format!("剩余 {:02}:{:02}", sec / 60, sec % 60)
            } else {
                deadline_label(Some(ms))
            };
            f.chip(Area(right, meta + 4, 92, 24), clock, fg, bg, bd);
            right -= 6;
        }
        // The native disclosure scrolls without drawing a permanent scrollbar.
        // Signal additional content only for a request that reaches its cap.
        if self.truncated {
            right -= 56;
            f.center(Area(right, meta, 54, 32), "更多 ↓", 11, MUTED);
        }
        let chip_w = if approval {
            94
        } else if step.is_some() {
            112
        } else {
            66
        };
        let tag_area = Area(x + GUTTER, meta + 4, chip_w, 24);
        f.card(tag_area, 12, t_bg, t_bd);
        if approval {
            f.glyph(Area(x + GUTTER + 8, meta + 9, 14, 14), "shield", t_fg);
            f.text(
                Area(x + GUTTER + 26, meta + 4, chip_w - 32, 24),
                state,
                -12,
                t_fg,
            );
        } else if let Some((index, total)) = step {
            f.center(tag_area, format!("{state} · {index}/{total}"), -12, t_fg);
            let length = W - 2 * GUTTER;
            let progress = ((length as u128 * index as u128) / total as u128) as i32;
            f.fill(Area(x + GUTTER, y + 54, length, 3), 2, BORDER_1);
            f.fill(Area(x + GUTTER, y + 54, progress.max(2), 3), 2, t_fg);
        } else {
            f.center(tag_area, state, -12, t_fg);
        }
        let label = if approval {
            s(row, "approvalTarget")
        } else {
            s(row, "questionHeader")
        };
        let left = x + GUTTER + chip_w + 8;
        if right - left >= 40 {
            f.text(Area(left, meta, right - left, 32), label, -12, FAINT);
        }
        f.outlined_button(
            identity,
            "详情",
            FAINT,
            BTN,
            BORDER_1,
            Cmd::Notice(format!(
                "{agent} · {}\r\n{}\r\n{}\r\n\r\n{}",
                headline(row),
                s(row, "cwd"),
                [s(row, "sessionId"), s(row, "sourceId"), s(row, "id")]
                    .into_iter()
                    .find(|s| !s.is_empty())
                    .unwrap_or(""),
                self.text
            )),
        );
        let body = y + FORM_TOP;
        f.card(
            Area(x + GUTTER, body - 5, W - 2 * GUTTER, self.body_height + 16),
            12,
            TILE,
            t_bd,
        );
        f.fill(
            Area(x + GUTTER + 3, body + 5, 3, self.body_height - 4),
            2,
            t_fg,
        );
        // Read back the scrollable control before delivering any decision.
        f.detail = Some((
            Area(x + 28, body + 3, W - 56, self.body_height),
            self.text.clone(),
        ));
        let mut line = body + self.body_height + 20;
        for (i, &label) in self.labels.iter().enumerate().skip(self.top).take(GROUP) {
            let active = app.choice == Some(i);
            let area = Area(x + GUTTER, line + 3, W - 2 * GUTTER, OPTION - 6);
            let (fill, border) = if active {
                (t_bg, t_fg)
            } else {
                (TILE, BORDER_1)
            };
            f.card(area, 11, fill, border);
            option_badge(f, x, line + OPTION / 2, i, active, t_fg);
            let desc = option_description(row, i);
            let (dy, h) = if desc.is_empty() {
                (3, OPTION - 6)
            } else {
                (6, 22)
            };
            f.text(Area(x + 60, line + dy, W - 113, h), label, -14, WHITE);
            if !desc.is_empty() {
                f.text(
                    Area(x + 60, line + 28, W - 113, 19),
                    desc,
                    12,
                    if active { t_fg } else { FAINT },
                );
            }
            f.hit(
                Area(x + GUTTER, line, W - 2 * GUTTER, OPTION),
                Cmd::Choose(key.clone(), i),
            );
            line += OPTION;
        }
        if self.input_height > 0 {
            let choice = !self.labels.is_empty();
            let a = Area(x + GUTTER, line + 3, W - 2 * GUTTER, self.input_height - 6);
            let open = app.choice.is_none();
            let selected = open && app.has_draft();
            let label = x + if choice { 60 } else { 28 };
            let right = x + W - if choice { 55 } else { 30 };
            let cy = a.1 + a.3 / 2;
            f.card(
                a,
                11,
                if open { INPUT } else { TILE },
                if selected { t_fg } else { BORDER_2 },
            );
            if choice {
                option_badge(f, x, cy, self.labels.len(), selected, t_fg);
            }
            f.text(
                Area(label, cy - 11, 40, 22),
                if choice { "其他" } else { "回答" },
                -13,
                if selected { t_fg } else { FAINT },
            );
            f.hit(a, Cmd::Other(key.clone()));
            f.fill(Area(label + 41, cy - 10, 1, 20), 0, BORDER_2);
            let text = label + 54;
            if open {
                f.input = Some(Area(text, a.1 + 12, right - text, a.3 - 24));
            } else {
                let draft = app.drafts.contains_key(&app.page);
                f.text(
                    Area(text, cy - 11, right - text, 22),
                    if draft {
                        "继续编辑草稿"
                    } else {
                        "自定义回答…"
                    },
                    12,
                    MUTED,
                );
            }
            line += self.input_height;
        }
        if self.error_height > 0 {
            let a = Area(x + GUTTER, line, W - 2 * GUTTER, self.error_height);
            let note = prompt_note(app, row);
            f.text(a, note, 12, DENY_FG);
            f.hit(a, Cmd::Notice(note.into()));
            line += self.error_height;
        }

        rule(f, x, line + 4);
        let footer = line + 15;
        let ready = app.can_decide(key, row);
        let handoff = return_request(row).is_some();
        if approval {
            if handoff {
                decision_styled(
                    f,
                    Area(x + 16, footer, 110, 34),
                    "交回原客户端",
                    SKY_FG,
                    BTN,
                    Some(BORDER_2),
                    Cmd::ReturnNative(key.clone()),
                    ready,
                );
            } else {
                f.text(
                    Area(x + GUTTER, footer, 193, 34),
                    if high_risk {
                        "高危操作，请逐项核对参数。"
                    } else {
                        "仅对本次请求生效"
                    },
                    12,
                    if high_risk { t_fg } else { FAINT },
                );
            }
            decision_styled(
                f,
                Area(x + 238, footer, 94, 34),
                "拒绝",
                DENY_FG,
                DENY_BG,
                Some(DENY_BD),
                Cmd::Approve(key.clone(), false),
                ready,
            );
            decision_styled(
                f,
                Area(x + 342, footer, 126, 34),
                if high_risk {
                    "核对并允许…"
                } else {
                    "本次允许"
                },
                ON_PRIMARY,
                PRIMARY,
                None,
                Cmd::Approve(key.clone(), true),
                ready,
            );
            return;
        }
        let more = self.labels.len() > GROUP;
        if more {
            let pages = self.labels.len().div_ceil(GROUP);
            f.outlined_button(
                Area(x + GUTTER, footer, 101, 34),
                format!("下组选项 {}/{}", self.top / GROUP + 1, pages),
                SKY_FG,
                BTN,
                BORDER_2,
                Cmd::More,
            );
        }
        if handoff {
            decision_styled(
                f,
                Area(x + if more { 124 } else { GUTTER }, footer, 98, 34),
                "交回原客户端",
                SKY_FG,
                BTN,
                Some(BORDER_2),
                Cmd::ReturnNative(key.clone()),
                ready,
            );
        }
        let skip = skip_request(row).is_some();
        if skip {
            decision_styled(
                f,
                Area(x + 264, footer, 86, 34),
                "跳过",
                WHITE,
                BTN,
                Some(BORDER_2),
                Cmd::Skip(key.clone()),
                ready,
            );
        }
        let submit = Area(x + 359, footer, 109, 34);
        decision_styled(
            f,
            submit,
            if step.is_some_and(|(index, total)| index < total) {
                "提交并继续"
            } else {
                "提交回答"
            },
            ON_PRIMARY,
            PRIMARY,
            None,
            Cmd::Send(app.page.clone()),
            ready && (app.choice.is_some() || (self.input_height > 0 && app.has_draft())),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previous_wraps_and_ignores_replaced_requests() {
        let snapshot = json!({"sessions": [
            {"id":"a", "request":"a1", "status":"approval", "detail":"A", "readonly":false},
            {"id":"b", "request":"b1", "status":"approval", "detail":"B", "readonly":false},
            {"id":"c", "request":"c1", "status":"approval", "detail":"C", "readonly":false}
        ]});
        let keys = prompt_queue(&snapshot);
        assert_eq!(keys.len(), 3);
        for key in &keys {
            let previous = previous_prompt(&snapshot, key).unwrap();
            assert_eq!(next_prompt(&snapshot, &previous).as_ref(), Some(key));
        }
        let mut stale = keys[0].clone();
        stale.request.push('2');
        assert_eq!(previous_prompt(&snapshot, &stale), None);
    }

    #[test]
    fn question_steps_require_a_valid_one_based_position() {
        for (index, expected) in [(0, None), (1, Some((1, 3))), (3, Some((3, 3))), (4, None)] {
            assert_eq!(
                question_step(
                    &json!({"status":"question", "questionIndex":index, "questionCount":3})
                ),
                expected
            );
        }
    }

    #[test]
    fn densest_prompt_keeps_three_visible_lines_and_all_actions() {
        assert!(PANEL_MAX - fixed_height(GROUP, 58, 24) >= 60);
    }
}

impl App {
    pub(super) fn connections(&self, f: &mut Frame, x: i32, y: i32) {
        let pane = f.panel.is_none();
        let watch = Area(x + 16, y + 58, W - 32, if pane || self.demo() { 54 } else { 32 });
        let note = match (self.demo(), self.quiet) {
            (false, true) => "专注模式已开启，仍可在待处理中作答。",
            _ => "读取本机日志和用量，仅在打开详情时载入聊天记录。",
        };
        if pane || self.demo() {
            f.card(Area(watch.0, watch.1, watch.2, if self.demo() { 102 } else { 54 }), 11, TILE, BORDER_1);
            f.text(Area(x + 30, y + 64, 260, 21), "本机观察", -14, WHITE);
            f.text(Area(x + 30, y + 85, 358, 20), note, 12, FAINT);
        } else {
            f.text(Area(x + 30, watch.1, 100, watch.3), "本机观察", -14, WHITE);
            if self.quiet {
                f.text(Area(x + 126, watch.1, 270, watch.3), note, 12, FAINT);
            }
        }
        f.setting_switch(watch, self.watching(), !self.demo());
        if self.demo() {
            f.fill(Area(x + 30, y + 112, W - 60, 1), 0, BORDER_SOFT);
            f.text(Area(x + 30, y + 112, 310, 48), "退出演示后可配置本机会话与问答接入。", 13, FAINT);
            f.button(Area(x + W - 118, y + 122, 88, 28), "退出演示", SKY, BTN, Cmd::Demo);
            f.text(Area(x + 16, y + 164, W - 32, 34), "接入方式", -14, WHITE);
            f.card(Area(x + 16, y + 198, W - 32, 168), 11, TILE, BORDER_1);
            for (i, (agent, title, detail)) in [
                ("Codex", "Codex 桌面端", "本机观察会尝试连接共享服务。同步实时问卷后可在这里作答。"),
                ("Antigravity", "Antigravity App", "启用扩展后可回复原会话。问答和命令复核可单独配置。"),
                ("ZCode", "ZCode", "可在本机接入问答、审批和本轮补充，按需添加即时回复扩展。"),
            ].into_iter().enumerate() {
                let top = y + 198 + i as i32 * 56;
                if i > 0 {
                    f.fill(Area(x + 30, top, W - 60, 1), 0, BORDER_SOFT);
                }
                f.logo(Area(x + 30, top + 16, 24, 24), agent, false);
                f.text(Area(x + 64, top + 6, W - 94, 23), title, -14, WHITE);
                f.text(Area(x + 64, top + 28, W - 94, 21), detail, 12, FAINT);
            }
            return;
        }
        f.hit(watch, Cmd::Watch);
        let desktop = &self.snapshot["desktop"];
        for (i, (agent, title, one, two, installed, activate, remove)) in [
            (
                "ZCode",
                "ZCode · 免插件接入",
                "问答、审批和本轮结束时补充。重启 ZCode 生效。",
                "空闲时可在远控选择原任务，或添加即时回复扩展。",
                "zReviewInstalled",
                "installZReview",
                "removeZReview",
            ),
            (
                "Antigravity",
                "Antigravity 问答与审批",
                "接收执行前审批和 agenthub_ask 提问。重启客户端后生效。",
                "内置问卷仍需在原客户端处理。",
                "agyReviewInstalled",
                "installAgyReview",
                "removeAgyReview",
            ),
            (
                "Codex",
                "Codex 问答与审批",
                match s(desktop, "codexLive") {
                    "connected" => "实时通道已连接，可回答已同步的问卷。",
                    "connecting" => "正在连接本机共享服务…",
                    "unavailable" => "共享服务不可用，自动重试中。请在 Codex 回答。",
                    _ => "开启本机观察后自动连接共享服务。",
                },
                "审批钩子仅用于单次审批，无法回填问卷。",
                "",
                "",
                "",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let gap = if pane { 12 } else { 6 };
            let top = watch.1 + watch.3 + gap + i as i32 * (100 + gap) + if i == 0 { 0 } else { 48 };
            f.card(
                Area(x + 16, top, W - 32, if i == 0 { 148 } else { 100 }),
                11,
                TILE,
                BORDER_1,
            );
            f.logo(Area(x + 30, top + 13, 24, 24), agent, false);
            f.text(Area(x + 64, top + 11, 180, 28), title, -14, WHITE);
            let enabled = !installed.is_empty() && desktop[installed] == true;
            let button = Area(x + 332, top + 10, 124, 30);
            if installed.is_empty() && !s(desktop, "codexHookConfig").is_empty() {
                let on = desktop["codexHookInstalled"] == true;
                f.button(Area(x + 216, top + 10, 108, 30),
                    if on { "移除审批…" } else { "启用审批…" },
                    if on { RED } else { SKY }, BTN,
                    Cmd::Setup(if on { "removeCodexHook" } else { "installCodexHook" }));
            }
            let (label, cmd) = if installed.is_empty() {
                (
                    if self.feedback == Some(Feedback::CodexConfig) {
                        "已复制 ✓"
                    } else {
                        "复制审批配置"
                    },
                    Cmd::CopyCodexConfig,
                )
            } else if enabled {
                ("移除接入…", Cmd::Setup(remove))
            } else if i == 0 && desktop["zReviewLegacy"] == true {
                ("升级接入…", Cmd::Setup(activate))
            } else {
                ("启用接入…", Cmd::Setup(activate))
            };
            if installed.is_empty() && s(desktop, "codexHookConfig").is_empty() {
                f.chip(
                    Area(button.0 + 10, button.1 + 4, button.2 - 14, 22),
                    "配置不可用",
                    MUTED,
                    NEUTRAL_BG,
                    NEUTRAL_BD,
                );
            } else {
                f.button(button, label, if enabled { RED } else { SKY }, BTN, cmd);
            }
            f.text(Area(x + 30, top + 44, W - 60, 22), one, 13, WHITE);
            f.text(Area(x + 30, top + 67, W - 60, 21), two, 12, FAINT);
            if i == 0 {
                if desktop["zReviewLegacy"] == true {
                    f.button(
                        Area(x + 248, top + 10, 78, 30),
                        "移除旧版",
                        RED,
                        BTN,
                        Cmd::Setup(remove),
                    );
                }
                f.fill(Area(x + 30, top + 96, W - 60, 1), 0, BORDER_SOFT);
                f.button(
                    Area(x + 26, top + 108, 121, 31),
                    "官方远控 ↗",
                    SKY,
                    BTN,
                    Cmd::ZRemote,
                );
                let slot = Area(x + 156, top + 108, 152, 31);
                if desktop["zcodeInline"] == true {
                    f.button(slot, "移除本地扩展", RED, BTN, Cmd::Setup("removeZInline"));
                } else if desktop["zcodeConnected"] == true {
                    f.chip(
                        Area(slot.0 + 12, slot.1 + 5, slot.2 - 24, 21),
                        "即时回复已连接",
                        ALLOW_FG,
                        ALLOW_BG,
                        ALLOW_BD,
                    );
                } else {
                    f.button(
                        slot,
                        "添加即时回复扩展",
                        WHITE,
                        BTN,
                        Cmd::Setup("installZInline"),
                    );
                }
                f.button(
                    Area(x + 317, top + 108, 139, 31),
                    "手动导出插件",
                    WHITE,
                    BTN,
                    Cmd::Setup("exportZcode"),
                );
            }
        }
    }
}
