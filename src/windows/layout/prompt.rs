//! Native prompt view. It has the same Target as the full detail page. All
//! edits and actions stay bound to a particular session AND request nonce.
use super::*;

pub(crate) const GROUP: usize = 4;
const OPTION: i32 = 50;
const GUTTER: i32 = 16;
const FORM_TOP: i32 = 90;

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
        let (body_height, truncated) = if row["status"] == "approval" {
            ((expanded_text_height(&text) + 16).clamp(96, 192), rows > 8)
        } else {
            (rows.clamp(1, 5) as i32 * 20 + 2, rows > 5)
        };
        let input_height = if can_edit(row) {
            if labels.is_empty() {
                76
            } else {
                44
            }
        } else {
            0
        };
        Some(Self {
            key,
            row,
            text,
            labels,
            body_height,
            truncated,
            top,
            input_height,
            error_height: if prompt_note(app, row).is_empty() {
                0
            } else {
                24
            },
        })
    }
    pub(super) fn height(&self) -> i32 {
        FORM_TOP
            + self.body_height
            + 20
            + OPTION * (self.labels.len() - self.top).min(GROUP) as i32
            + self.input_height
            + 58
            + self.error_height
    }

    pub(super) fn draw(&self, app: &App, f: &mut Frame, x: i32, y: i32) {
        let Self { key, row, .. } = *self;
        let approval = row["status"] == "approval";
        let agent = s(row, "agent");
        let queue = prompt_queue(&app.snapshot);
        let top = y + 8;
        tool_btn(f, x + 8, top, "back", WHITE, false, Cmd::Back);
        f.card(Area(x + 44, top + 3, 26, 26), 8, ICON_WELL, BORDER_1);
        f.logo(Area(x + 48, top + 7, 18, 18), agent, true);
        let title = if headline(row) == agent {
            agent.into()
        } else {
            format!("{agent}  ·  {}", headline(row))
        };
        let multiple = queue.len() > 1;
        let actions = x + if multiple { 346 } else { 437 };
        let linked = !app.demo() && origin_control(f, Area(actions - 102, top, 98, 32), row);
        let title_end = actions - if linked {
            106
        } else if app.demo() {
            48
        } else {
            6
        };
        f.text(Area(x + 77, top, title_end - x - 77, 32), title, -14, WHITE);
        if app.demo() {
            f.chip(Area(actions - 46, top + 6, 40, 20), "演示", WARN_FG, WARN_BG, WARN_BD);
        }
        if multiple {
            let index = queue.iter().position(|k| k == key).unwrap_or(0) + 1;
            let area = Area(actions, top + 4, 88, 24);
            f.chip(area, format!("待办 {index}/{} ›", queue.len()), SKY_FG, SKY_BG, SKY_BD);
            f.hit(Area(actions, top, 90, 32), Cmd::NextPrompt(key.clone()));
        }
        tool_btn(f, x + 441, top, "down", FAINT, false, Cmd::Fold);

        // Keep identifiers and paths available on demand. A known deadline
        // always gets its own space, even when the question header is long.
        let meta = y + 50;
        let identity = Area(x + W - GUTTER - 52, meta + 4, 52, 24);
        let mut right = identity.0 - 6;
        if !history(row).is_empty() {
            right -= 54;
            let history = Area(right, meta + 4, 50, 24);
            f.outlined_button(history, "历史", SKY_FG, BTN, BORDER_1, Cmd::HistoryView(key.clone()));
            right -= 6;
        }
        if let Some(ms) = deadline_left(row, wall_ms()) {
            right -= 96;
            let (fg, bg, bd) = match ms {
                0 => (DENY_FG, DENY_BG, DENY_BD),
                1..=15_000 => (WARN_FG, WARN_BG, WARN_BD),
                _ => (FAINT, NEUTRAL_BG, NEUTRAL_BD),
            };
            f.chip(Area(right, meta + 4, 92, 24), deadline_label(Some(ms)), fg, bg, bd);
            right -= 6;
        }
        // The native disclosure scrolls without drawing a permanent scrollbar.
        // Signal additional content only for a request that reaches its cap.
        if self.truncated {
            right -= 56;
            f.center(Area(right, meta, 54, 32), "更多 ↓", 11, MUTED);
        }
        let tag = match s(row, "questionHeader").trim() {
            _ if approval => "操作审批",
            "" if self.labels.is_empty() => "回复",
            "" => "选择回答",
            name => name,
        };
        let label = if !approval && n(row, "questionCount") > 1 {
            format!("{}/{}  {tag}", n(row, "questionIndex").max(1), n(row, "questionCount"))
        } else {
            tag.to_owned()
        };
        let max_w = (right - (x + GUTTER) - 6).clamp(62, 176);
        let text_w: i32 = label
            .chars()
            .map(|c| if c.is_ascii() { 7 } else { 13 })
            .sum();
        let chip_w = (text_w + if approval { 38 } else { 24 }).clamp(62, max_w);
        let (t_fg, t_bg, t_bd) = if approval {
            (WARN_FG, WARN_BG, WARN_BD)
        } else {
            (SKY_FG, SKY_BG, SKY_BD)
        };
        let tag_area = Area(x + GUTTER, meta + 4, chip_w, 24);
        f.card(tag_area, 12, t_bg, t_bd);
        if approval {
            f.glyph(Area(x + GUTTER + 8, meta + 9, 14, 14), "shield", t_fg);
            f.text(Area(x + GUTTER + 26, meta + 4, chip_w - 32, 24), label, -12, t_fg);
        } else {
            f.center(tag_area, label, -12, t_fg);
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
            BORDER_1,
        );
        // Read back the scrollable control before delivering any decision.
        f.detail = Some((
            Area(x + 28, body + 3, W - 56, self.body_height),
            self.text.clone(),
        ));
        let mut line = body + self.body_height + 20;
        let visible = (self.labels.len() - self.top).min(GROUP);
        for (i, &label) in self.labels.iter().enumerate().skip(self.top).take(GROUP) {
            let active = app.choice == Some(i);
            let area = Area(x + GUTTER, line + 3, W - 2 * GUTTER, OPTION - 6);
            if active {
                f.card(area, 10, 0x0e1d2c | RESOLVED, SKY);
            } else {
                f.card(area, 10, TILE, BORDER_1);
            }
            let mark = Area(x + 28, line + 14, 22, 22);
            if active {
                f.fill(mark, 7, SKY);
                f.glyph(Area(x + 31, line + 17, 16, 16), "check", ON_PRIMARY);
            } else {
                f.card(mark, 7, BTN, BORDER_2);
                f.center(mark, (i + 1).to_string(), -12, FAINT);
            }
            let desc = option_description(row, i);
            let (dy, h) = if desc.is_empty() { (3, OPTION - 6) } else { (6, 20) };
            f.text(Area(x + 60, line + dy, W - 88, h), label, -14, WHITE);
            if !desc.is_empty() {
                f.text(
                    Area(x + 60, line + 25, W - 88, 19),
                    desc,
                    12,
                    if active { SKY_FG } else { FAINT },
                );
            }
            f.hit(Area(x + GUTTER, line, W - 2 * GUTTER, OPTION), Cmd::Choose(key.clone(), i));
            line += OPTION;
        }
        if self.input_height > 0 {
            let gap = if visible > 0 { 8 } else { 0 };
            let height = self.input_height - gap;
            let a = Area(x + GUTTER, line + gap, W - 2 * GUTTER, height);
            let open = app.choice.is_none();
            if open {
                f.card(a, 10, INPUT, SKY);
            } else {
                f.card(a, 10, TILE, BORDER_1);
            }
            let caption = if self.labels.is_empty() {
                "回答"
            } else {
                "其他"
            };
            f.text(
                Area(x + 28, a.1 + 8, 44, 20),
                caption,
                -13,
                if open { SKY_FG } else { FAINT },
            );
            f.hit(a, Cmd::Other(key.clone()));
            if open {
                f.fill(Area(x + 68, a.1 + 8, 1, 20), 0, BORDER_2);
                f.input = Some(Area(x + 80, a.1 + 7, W - 110, height - 14));
            } else {
                let draft = app.drafts.contains_key(&app.page);
                f.text(
                    Area(x + 80, a.1 + 8, 340, 20),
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

        let footer = line + 13;
        let ready = app.can_decide(key, row);
        let handoff = return_request(row).is_some();
        if approval {
            if handoff {
                decision_styled(
                    f,
                    Area(x + 16, footer, 110, 32),
                    "交回原客户端",
                    SKY_FG,
                    BTN,
                    Some(BORDER_2),
                    Cmd::ReturnNative(key.clone()),
                    ready,
                );
            }
            decision_styled(
                f,
                Area(x + 258, footer, 94, 32),
                "拒绝",
                DENY_FG,
                DENY_BG,
                Some(DENY_BD),
                Cmd::Approve(key.clone(), false),
                ready,
            );
            decision_styled(
                f,
                Area(x + 360, footer, 108, 32),
                "允许本次",
                ALLOW_FG,
                ALLOW_BG,
                Some(ALLOW_BD),
                Cmd::Approve(key.clone(), true),
                ready,
            );
            return;
        }
        let more = self.labels.len() > GROUP;
        if more {
            let pages = self.labels.len().div_ceil(GROUP);
            f.outlined_button(
                Area(x + GUTTER, footer, 101, 32),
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
                Area(x + if more { 124 } else { GUTTER }, footer, 98, 32),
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
                Area(x + 264, footer, 86, 32),
                "跳过",
                WHITE,
                BTN,
                Some(BORDER_2),
                Cmd::Skip(key.clone()),
                ready,
            );
        }
        let submit = Area(x + 359, footer, 109, 32);
        decision_styled(
            f,
            submit,
            "提交回答",
            ON_PRIMARY,
            PRIMARY,
            None,
            Cmd::Send(app.page.clone()),
            ready && (app.choice.is_some() || self.input_height > 0),
        );
    }
}

impl App {
    pub(super) fn connections(&self, f: &mut Frame, x: i32, y: i32) {
        let desktop = &self.snapshot["desktop"];
        let note = if self.demo() {
            "演示模式中无法更改接入。"
        } else if !self.watching() {
            "请在设置中开启本机观察。"
        } else if self.quiet {
            "通知已关闭，可在待处理中作答。"
        } else {
            ""
        };
        if !note.is_empty() {
            f.text(Area(x + 18, y + 56, W - 36, 28), note, 13, FAINT);
        }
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
                "本机观察可接收兼容版本的提问。",
                "将审批配置合并到 Codex 钩子设置，保留已有条目。",
                "",
                "",
                "",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let inset = if note.is_empty() { 62 } else { 91 };
            let top = y + inset + i as i32 * 119 + if i == 0 { 0 } else { 44 };
            f.card(
                Area(x + 14, top, W - 28, if i == 0 { 153 } else { 109 }),
                13,
                TILE,
                BORDER_1,
            );
            f.card(Area(x + 26, top + 12, 28, 28), 8, ICON_WELL, BORDER_1);
            f.logo(Area(x + 31, top + 17, 18, 18), agent, true);
            f.text(Area(x + 63, top + 12, 180, 28), title, -14, WHITE);
            let enabled = !installed.is_empty() && desktop[installed] == true;
            let button = Area(x + 332, top + 10, 124, 30);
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
            if self.demo() || (installed.is_empty() && s(desktop, "codexHookConfig").is_empty()) {
                f.chip(
                    Area(button.0 + 10, button.1 + 4, button.2 - 14, 22),
                    if self.demo() { label } else { "配置不可用" },
                    MUTED,
                    NEUTRAL_BG,
                    NEUTRAL_BD,
                );
            } else {
                f.button(button, label, if enabled { RED } else { SKY }, BTN, cmd);
            }
            f.text(Area(x + 26, top + 49, W - 52, 22), one, 13, WHITE);
            f.text(Area(x + 26, top + 74, W - 52, 21), two, 12, FAINT);
            if i == 0 && !self.demo() {
                if desktop["zReviewLegacy"] == true {
                    f.button(Area(x + 248, top + 10, 78, 30), "移除旧版", RED, BTN, Cmd::Setup(remove));
                }
                f.fill(Area(x + 26, top + 98, W - 52, 1), 0, BORDER_SOFT);
                f.button(Area(x + 26, top + 108, 121, 31), "官方远控 ↗", SKY, BTN, Cmd::ZRemote);
                let slot = Area(x + 156, top + 108, 152, 31);
                if desktop["zcodeInline"] == true {
                    f.button(slot, "移除本地扩展", RED, BTN, Cmd::Setup("removeZInline"));
                } else if desktop["zcodeConnected"] == true {
                    f.chip(Area(slot.0 + 12, slot.1 + 5, slot.2 - 24, 21), "即时回复已连接", ALLOW_FG, ALLOW_BG, ALLOW_BD);
                } else {
                    f.button(slot, "添加即时回复扩展", WHITE, BTN, Cmd::Setup("installZInline"));
                }
                f.button(Area(x + 317, top + 108, 139, 31), "手动导出插件", WHITE, BTN, Cmd::Setup("exportZcode"));
            }
        }
    }
}
