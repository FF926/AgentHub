//! Native prompt view. It has the same Target as the full detail page. All
//! edits and actions stay bound to a particular session AND request nonce.
use super::*;

pub(crate) const GROUP: usize = 4;
const OPTION: i32 = 50;
const GUTTER: i32 = 16;
const ACTION: u32 = 0x0066cc;
const FORM_TOP: i32 = 90;

// Disabled decisions have no hit region. A press that starts while the
// guard is active cannot become a click even if its release arrives later.
fn decision(f: &mut Frame, area: Area, title: &str, fg: u32, bg: u32, cmd: Cmd, ready: bool) {
    if ready {
        f.button(area, title, fg, bg, cmd);
    } else {
        f.fill(area, 9, BTN);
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
        tool(f, x + 5, top, "back", FAINT, Cmd::Back);
        f.logo(Area(x + 39, top + 6, 20, 20), agent, true);
        let title = if headline(row) == agent {
            agent.into()
        } else {
            format!("{agent}  ·  {}", headline(row))
        };
        let multiple = queue.len() > 1;
        let actions = x + if multiple { 346 } else { 437 };
        let linked = !app.demo() && origin_control(f, Area(actions - 98, top, 98, 32), row);
        let title_end = actions - if linked {
            102
        } else if app.demo() {
            45
        } else {
            4
        };
        f.text(Area(x + 67, top, title_end - x - 67, 32), title, -14, WHITE);
        if app.demo() {
            f.center(Area(actions - 42, top, 42, 32), "演示", 12, AMBER);
        }
        if multiple {
            let index = queue.iter().position(|k| k == key).unwrap_or(0) + 1;
            let area = Area(actions, top, 91, 32);
            f.center(area, format!("待办 {index}/{}  ›", queue.len()), 12, SKY);
            f.hit(area, Cmd::NextPrompt(key.clone()));
        }
        tool(f, x + 441, top, "down", WHITE, Cmd::Fold);
        rule(f, x, y + 47);

        // Keep identifiers and paths available on demand. A known deadline
        // always gets its own space, even when the question header is long.
        let meta = y + 50;
        let identity = Area(x + W - GUTTER - 54, meta, 54, 32);
        let mut right = identity.0;
        if !history(row).is_empty() {
            right -= 54;
            let history = Area(right, meta, 54, 32);
            f.center(history, "历史", 13, SKY);
            f.hit(history, Cmd::HistoryView(key.clone()));
        }
        if let Some(ms) = deadline_left(row, wall_ms()) {
            right -= 99;
            let color = match ms {
                0 => RED,
                1..=15_000 => AMBER,
                _ => FAINT,
            };
            f.center(Area(right, meta, 99, 32), deadline_label(Some(ms)), 12, color);
        }
        // The native disclosure scrolls without drawing a permanent scrollbar.
        // Signal additional content only for a request that reaches its cap.
        if self.truncated {
            right -= 64;
            f.center(Area(right, meta, 64, 32), "更多 ↓", 12, FAINT);
        }
        let mut heading = x + GUTTER;
        if approval {
            f.glyph(Area(heading, meta + 7, 18, 18), "shield", AMBER);
            heading += 24;
        }
        let tag = match s(row, "questionHeader").trim() {
            _ if approval => "操作审批",
            "" if self.labels.is_empty() => "回复",
            "" => "选择回答",
            name => name,
        };
        let label = if !approval && n(row, "questionCount") > 1 {
            format!("{}/{}   {tag}", n(row, "questionIndex").max(1), n(row, "questionCount"))
        } else {
            tag.to_owned()
        };
        f.text(Area(heading, meta, right - heading - 6, 32), label, -14, WHITE);
        f.center(identity, "详情", 13, SKY);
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
            Area(x + GUTTER, body - 5, W - 2 * GUTTER, self.body_height + 16),
            11,
            TILE,
        );
        // Read back the scrollable control before delivering any decision.
        f.detail = Some((
            Area(x + 28, body + 3, W - 56, self.body_height),
            self.text.clone(),
        ));
        let mut line = body + self.body_height + 20;
        let visible = (self.labels.len() - self.top).min(GROUP);
        if visible > 0 {
            f.fill(
                Area(x + GUTTER, line, W - 2 * GUTTER, visible as i32 * OPTION),
                11,
                TILE,
            );
        }
        for (i, &label) in self.labels.iter().enumerate().skip(self.top).take(GROUP) {
            let active = app.choice == Some(i);
            let area = Area(x + GUTTER, line, W - 2 * GUTTER, OPTION);
            if i > self.top && !active && app.choice != Some(i - 1) {
                f.fill(Area(x + 58, line, W - 86, 1), 0, mix(TILE, WHITE, 0.12));
            }
            if active {
                f.fill(area, 10, mix(TILE, ACTION, 0.33));
            }
            let mark = Area(x + 28, line + 14, 22, 22);
            f.fill(mark, 11, if active { ACTION } else { BTN });
            if active {
                f.glyph(Area(x + 31, line + 17, 16, 16), "check", ON_PRIMARY);
            } else {
                f.center(mark, (i + 1).to_string(), 12, WHITE);
            }
            let desc = option_description(row, i);
            let (dy, h) = if desc.is_empty() { (0, OPTION) } else { (4, 22) };
            f.text(Area(x + 60, line + dy, W - 88, h), label, -14, WHITE);
            if !desc.is_empty() {
                f.text(
                    Area(x + 60, line + 25, W - 88, 20),
                    desc,
                    12,
                    if active { mix(WHITE, SKY, 0.25) } else { FAINT },
                );
            }
            f.hit(area, Cmd::Choose(key.clone(), i));
            line += OPTION;
        }
        if self.input_height > 0 {
            let gap = if visible > 0 { 8 } else { 0 };
            let height = self.input_height - gap;
            let a = Area(x + GUTTER, line + gap, W - 2 * GUTTER, height);
            let open = app.choice.is_none();
            if open {
                f.fill(a, 10, mix(INPUT, SKY, 0.65));
                f.fill(Area(a.0 + 1, a.1 + 1, a.2 - 2, a.3 - 2), 9, INPUT);
            } else {
                f.fill(a, 10, TILE);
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
                if open { SKY } else { FAINT },
            );
            f.hit(a, Cmd::Other(key.clone()));
            if open {
                f.fill(Area(x + 68, a.1 + 8, 1, 20), 0, BTN);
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
                    FAINT,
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

        let footer = line + 13;
        let ready = app.can_decide(key, row);
        let handoff = return_request(row).is_some();
        if approval {
            if handoff {
                decision(
                    f,
                    Area(x + 16, footer, 110, 32),
                    "交回原客户端",
                    SKY,
                    TILE,
                    Cmd::ReturnNative(key.clone()),
                    ready,
                );
            }
            decision(
                f,
                Area(x + 258, footer, 94, 32),
                "拒绝",
                RED,
                BTN,
                Cmd::Approve(key.clone(), false),
                ready,
            );
            decision(
                f,
                Area(x + 360, footer, 108, 32),
                "允许本次",
                WHITE,
                ACTION,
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
        if skip {
            decision(
                f,
                Area(x + 264, footer, 86, 32),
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
            WHITE,
            ACTION,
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
            f.fill(Area(x + 13, top, W - 26, if i == 0 { 153 } else { 109 }), 14, TILE);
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
            } else if i == 0 && desktop["zReviewLegacy"] == true {
                ("升级接入…", Cmd::Setup(activate))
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
                    FAINT,
                );
            } else {
                f.button(button, label, if enabled { RED } else { SKY }, BTN, cmd);
            }
            f.text(Area(x + 27, top + 49, W - 54, 23), one, 13, WHITE);
            f.text(Area(x + 27, top + 75, W - 54, 22), two, 12, FAINT);
            if i == 0 && !self.demo() {
                if desktop["zReviewLegacy"] == true {
                    f.button(Area(x + 246, top + 9, 78, 32), "移除旧版", RED, BTN, Cmd::Setup(remove));
                }
                f.button(Area(x + 26, top + 105, 121, 32), "官方远控 ↗", SKY, BTN, Cmd::ZRemote);
                let slot = Area(x + 156, top + 105, 152, 32);
                if desktop["zcodeInline"] == true {
                    f.button(slot, "移除本地扩展", RED, BTN, Cmd::Setup("removeZInline"));
                } else if desktop["zcodeConnected"] == true {
                    f.center(slot, "即时回复已连接", 13, MINT);
                } else {
                    f.button(slot, "添加即时回复扩展", WHITE, BTN, Cmd::Setup("installZInline"));
                }
                f.button(Area(x + 317, top + 105, 139, 32), "手动导出插件", WHITE, BTN, Cmd::Setup("exportZcode"));
            }
        }
    }
}
