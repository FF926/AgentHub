//! Native prompt view. It has the same Target as the full detail page. All
//! edits and actions stay bound to a particular session AND request nonce.
use super::*;

pub(crate) const GROUP: usize = 4;
const OPTION: i32 = 54;
const GUTTER: i32 = 16;
const ACCENT: u32 = 0x233247;
const MUTED: u32 = 0xa5b1c3;
const FORM_TOP: i32 = 82;

// Disabled decisions have no hit region. A press that starts while the
// guard is active cannot become a click even if its release arrives later.
fn decision(f: &mut Frame, area: Area, title: &str, fg: u32, bg: u32, cmd: Cmd, ready: bool) {
    if ready {
        f.button(area, title, fg, bg, cmd);
    } else {
        f.fill(area, 13, BTN);
        f.center(area, title, 13, FAINT);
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
        let body_height = if row["status"] == "approval" {
            expanded_text_height(&text).max(124) + 76
        } else {
            let lines = text
                .lines()
                .map(|line| {
                    line.chars()
                        .map(|ch| if ch.is_ascii() { 1 } else { 2 })
                        .sum::<usize>()
                        .div_ceil(52)
                        .max(1)
                })
                .sum::<usize>();
            (lines.clamp(1, 5) as i32) * 20 + 2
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
        let top = y + 6;
        tool(f, x + 5, top, "back", FAINT, Cmd::Back);
        f.logo(Area(x + 39, top + 6, 20, 20), agent, true);
        let title = if headline(row) == agent {
            agent.into()
        } else {
            format!("{agent}  ·  {}", headline(row))
        };
        let linked = !app.demo() && origin_control(f, Area(x + 246, top, 98, 32), row);
        f.text(
            Area(x + 67, top, if linked { 173 } else { 239 }, 32),
            title,
            -14,
            WHITE,
        );
        if app.demo() {
            f.center(Area(x + 307, top, 37, 32), "演示", 12, AMBER);
        }
        if queue.len() > 1 {
            let index = queue.iter().position(|k| k == key).unwrap_or(0) + 1;
            let a = Area(x + 347, top, 92, 32);
            f.center(a, format!("待办 {index}/{}  ›", queue.len()), 12, SKY);
            f.hit(a, Cmd::NextPrompt(key.clone()));
        }
        tool(f, x + 441, top, "down", WHITE, Cmd::Fold);
        rule(f, x, y + 42);
        let tag = match s(row, "questionHeader") {
            _ if approval => "操作审批",
            "" if self.labels.is_empty() => "待回答",
            "" => "选择回答",
            value => value,
        };
        let tag_color = if approval { AMBER } else { SKY };
        let left = deadline_left(row, wall_ms());
        let numbered = !approval && n(row, "questionCount") > 1;
        let badge = (tag
            .chars()
            .map(|c| if c.is_ascii() { 8 } else { 13 })
            .sum::<i32>()
            + 20)
            .clamp(64, if numbered && left.is_some() { 96 } else { 148 });
        f.fill(
            Area(x + GUTTER, y + 50, badge, 22),
            7,
            if approval { 0x302514 } else { ACCENT },
        );
        f.center(
            Area(x + GUTTER + 3, y + 50, badge - 6, 22),
            tag,
            -12,
            tag_color,
        );
        let mut info_x = x + GUTTER + badge + 8;
        if numbered {
            f.text(
                Area(info_x, y + 46, 66, 30),
                format!(
                    "第 {}/{} 题",
                    n(row, "questionIndex").max(1),
                    n(row, "questionCount")
                ),
                12,
                FAINT,
            );
            info_x += 70;
        }
        if approval || left.is_some() {
            f.text(
                Area(info_x, y + 46, x + 270 - info_x, 30),
                deadline_label(left),
                12,
                if left == Some(0) { RED } else { FAINT },
            );
            if approval && self.body_height >= 252 {
                f.text(Area(x + 192, y + 46, 77, 30), "滚动核对 ↓", 12, SKY);
            }
        } else if expanded_text_height(&self.text) > self.body_height + 12
            && self.body_height >= 100
            && n(row, "questionCount") <= 1
        {
            f.text(
                Area(x + GUTTER + badge + 8, y + 46, 98, 30),
                "滚动查看全文",
                12,
                FAINT,
            );
        }
        if !history(row).is_empty() {
            let a = Area(x + 272, y + 46, 83, 30);
            f.center(a, "历史消息", 12, SKY);
            f.hit(a, Cmd::HistoryView(key.clone()));
        }
        let identity = Area(x + 355, y + 46, 114, 30);
        f.center(identity, format!("{}  ›", short_id(row)), 12, FAINT);
        f.hit(
            identity,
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
        f.fill(
            Area(x + GUTTER, body - 5, W - 2 * GUTTER, self.body_height + 12),
            11,
            TILE,
        );
        // Read back the scrollable control before delivering any decision.
        f.detail = Some((
            Area(x + 28, body + 1, W - 56, self.body_height),
            self.text.clone(),
        ));
        let mut line = body + self.body_height + 20;
        for (i, &label) in self.labels.iter().enumerate().skip(self.top).take(GROUP) {
            let active = app.choice == Some(i);
            let area = Area(x + GUTTER, line, W - 2 * GUTTER, OPTION - 5);
            f.fill(area, 11, if active { 0x1b3a37 } else { TILE });
            f.fill(
                Area(x + 27, line + 13, 23, 23),
                7,
                if active { MINT } else { ACCENT },
            );
            f.center(
                Area(x + 27, line + 13, 23, 23),
                (i + 1).to_string(),
                -13,
                if active { BASE } else { SKY },
            );
            let desc = option_description(row, i);
            let (dy, h) = if desc.is_empty() {
                (0, OPTION - 5)
            } else {
                (4, 21)
            };
            f.text(
                Area(x + 61, line + dy, W - 116, h),
                label,
                -14,
                if active { MINT } else { WHITE },
            );
            if !desc.is_empty() {
                f.text(Area(x + 61, line + 24, W - 115, 20), desc, 12, FAINT);
            }
            if active {
                f.glyph(Area(x + 435, line + 14, 20, 20), "check", MINT);
            }
            f.hit(area, Cmd::Choose(key.clone(), i));
            line += OPTION;
        }
        if self.input_height > 0 {
            let a = Area(x + GUTTER, line, W - 2 * GUTTER, self.input_height - 4);
            let open = app.choice.is_none();
            f.fill(a, 11, if open { INPUT } else { TILE });
            let caption = if self.labels.is_empty() {
                "回答"
            } else {
                "其他"
            };
            f.text(
                Area(x + 28, line + 10, 44, 20),
                caption,
                -13,
                if open { SKY } else { FAINT },
            );
            f.hit(a, Cmd::Other(key.clone()));
            if open {
                f.fill(Area(x + 68, line + 10, 1, 20), 0, 0x393c41);
                f.input = Some(Area(x + 80, line + 10, W - 110, self.input_height - 22));
            } else {
                let draft = app.drafts.contains_key(&app.page);
                f.text(
                    Area(x + 80, line + 10, 340, 20),
                    if draft {
                        "继续编辑已保留的草稿"
                    } else {
                        "输入自己的回答…"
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
            f.text(a, note, 12, RED);
            f.hit(a, Cmd::Notice(note.into()));
            line += self.error_height;
        }
        rule(f, x, line + 6);
        let footer = line + 15;
        let ready = app.can_decide(key, row);
        let handoff = return_request(row).is_some();
        if approval {
            if handoff {
                decision(
                    f,
                    Area(x + 16, footer, 145, 32),
                    "交回原客户端",
                    SKY,
                    TILE,
                    Cmd::ReturnNative(key.clone()),
                    ready,
                );
            } else {
                f.text(Area(x + 19, footer, 154, 32), "仅对本次请求生效", 12, FAINT);
            }
            f.button(
                Area(x + 187, footer, 76, 32),
                "收起",
                FAINT,
                TILE,
                Cmd::Fold,
            );
            decision(
                f,
                Area(x + 272, footer, 79, 32),
                "拒绝",
                RED,
                0x311a1e,
                Cmd::Approve(key.clone(), false),
                ready,
            );
            decision(
                f,
                Area(x + 360, footer, 108, 32),
                "允许本次",
                BASE,
                MINT,
                Cmd::Approve(key.clone(), true),
                ready,
            );
            return;
        }
        let more = self.labels.len() > GROUP;
        if more {
            let pages = self.labels.len().div_ceil(GROUP);
            f.button(
                Area(x + GUTTER, footer, 101, 32),
                format!("下组选项 {}/{}", self.top / GROUP + 1, pages),
                SKY,
                TILE,
                Cmd::More,
            );
        } else if !handoff {
            let hint = if self.input_height > 0 && self.labels.is_empty() && app.choice.is_none() {
                "Ctrl + Enter 提交文本"
            } else {
                "数字键选择   Enter 提交"
            };
            f.text(Area(x + 20, footer, 183, 32), hint, 12, MUTED);
        }
        if handoff {
            decision(
                f,
                Area(x + if more { 124 } else { GUTTER }, footer, 98, 32),
                "交回原客户端",
                SKY,
                TILE,
                Cmd::ReturnNative(key.clone()),
                ready,
            );
        }
        let skip = skip_request(row).is_some();
        let hide = Area(x + if skip { 226 } else { 292 }, footer, 51, 32);
        f.center(hide, "收起", 13, FAINT);
        f.hit(hide, Cmd::Fold);
        if skip {
            decision(
                f,
                Area(x + 283, footer, 67, 32),
                "跳过",
                WHITE,
                BTN,
                Cmd::Skip(key.clone()),
                ready,
            );
        }
        let submit = Area(x + 359, footer, 109, 32);
        decision(
            f,
            submit,
            "提交回答",
            BASE,
            MINT,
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
            "系统通知已关闭。请到待处理列表作答。"
        } else {
            "收到可回答的请求时展开卡片，收起会保留待办。"
        };
        f.text(Area(x + 18, y + 56, W - 36, 28), note, 13, FAINT);
        for (i, (agent, title, one, two, installed, activate, remove)) in [
            (
                "ZCode",
                "ZCode 本机问答",
                "接收本机问题和单次审批。重启 ZCode 后生效。",
                "会话读写插件需在上一级单独配置。",
                "zReviewInstalled",
                "installZReview",
                "removeZReview",
            ),
            (
                "Antigravity",
                "反重力问答与命令复核",
                "支持执行前复核及 agenthub_ask 提问，启用后请重启客户端。",
                "内置问卷仍需在原客户端处理。",
                "agyReviewInstalled",
                "installAgyReview",
                "removeAgyReview",
            ),
            (
                "Codex",
                "Codex 问答与审批",
                "兼容版本通过本机观察接收问答。审批接入需手动配置。",
                "复制配置后请合并到 Codex 钩子设置，保留已有条目。",
                "",
                "",
                "",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let top = y + 91 + i as i32 * 119;
            f.fill(Area(x + 13, top, W - 26, 109), 14, TILE);
            f.logo(Area(x + 27, top + 15, 22, 22), agent, true);
            f.text(Area(x + 60, top + 12, 227, 26), title, -14, WHITE);
            let enabled = !installed.is_empty() && desktop[installed] == true;
            let button = Area(x + 330, top + 9, 126, 32);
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
            } else {
                ("启用接入…", Cmd::Setup(activate))
            };
            if self.demo() || (installed.is_empty() && s(desktop, "codexHookConfig").is_empty()) {
                f.center(
                    button,
                    if self.demo() {
                        label
                    } else {
                        "配置不可用"
                    },
                    13,
                    MUTED,
                );
            } else {
                f.button(button, label, if enabled { RED } else { MINT }, BTN, cmd);
            }
            f.text(Area(x + 27, top + 49, W - 54, 23), one, 13, WHITE);
            f.text(Area(x + 27, top + 75, W - 54, 22), two, 12, FAINT);
        }
    }
}
