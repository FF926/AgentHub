//! A separate send surface for drafts containing history excerpts. The native
//! preview is plain text, so every character the user approves remains visible.
use super::*;

pub(crate) fn review_document(agent: &str, cwd: &str, body: &str) -> String {
    format!("目标智能体　{agent}\r\n工作目录　{cwd}\r\n\r\n发送全文\r\n{body}")
}

impl App {
    /// Never recreate a saved, possibly redacted excerpt from the transcript.
    /// The original request remains the identity across destination changes.
    pub(crate) fn context_draft(&self, key: &Target) -> Option<&Page> {
        self.drafts
            .keys()
            .find(|p| matches!(p, Page::Project(_, source, _, true) if source == key))
    }

    pub(super) fn context_label(&self, key: &Target) -> &'static str {
        if self.context_draft(key).is_some() {
            "继续独立会话草稿…"
        } else {
            "带节选新建会话…"
        }
    }

    // Use isolated data, including a simulated provider. Exercise both native
    // controls without ever confirming a start command or reading user history.
    pub(crate) unsafe fn smoke_context_review(&mut self) -> bool {
        let agent = "Antigravity";
        let cwd = r"D:\Projects\LakeMonitor";
        let key = Target {
            id: "review-fixture".into(),
            request: "local".into(),
        };
        let page = Page::Project(agent, key.clone(), cwd.into(), true);
        let body = "历史节选\r\n用户：核对两个时相的水面变化。\r\n助手：共同覆盖区域内新增 1.9 km²。\r\n\r\n请按区域汇总差异并列明采集时间。";
        let providers = self.snapshot["providers"].take();
        self.snapshot["providers"] = json!([{"agent":agent, "canStart":true}]);
        self.page(page.clone());
        self.drafts.insert(page.clone(), body.to_owned());
        self.refresh();
        let edit_ok = read_text(self.input) == body
            && read_text(self.detail) == cwd
            && VIEW.with(|v| {
                v.borrow()
                    .smoke_named(self.hwnd, "agenthub-review-edit.bmp")
            });
        self.send(page.clone());
        self.refresh();
        let preview_ok = self.reading
            && self.bound.is_none()
            && read_text(self.detail) == review_document(agent, cwd, body)
            && VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-review.bmp"));
        self.review_draft(false);
        self.refresh();
        let restored = self.bound.as_ref() == Some(&page) && read_text(self.input) == body;
        let redacted = "仅保留已核对的节选。";
        SetWindowTextW(self.input, wide(redacted).as_ptr());
        self.retarget_project("Codex", key.clone(), r"D:\Projects\Review".into());
        let selected = self.page.clone();
        self.refresh();
        self.page(Page::Tasks);
        self.refresh();
        let different = Target {
            request: "replaced".into(),
            ..key.clone()
        };
        let resumable = self.context_draft(&key) == Some(&selected)
            && self.context_draft(&different).is_none()
            && self.drafts.get(&selected).map(String::as_str) == Some(redacted);
        self.bound = None;
        self.drafts.remove(&selected);
        self.drafts.remove(&page);
        self.snapshot["providers"] = providers;
        edit_ok && preview_ok && restored && resumable
    }

    pub(super) fn review_context(&self, f: &mut Frame, x: i32, y: i32, agent: &'static str) {
        let preview = self.reading;
        let change_mode = |read| Cmd::ReviewContext(self.page.clone(), read);
        f.logo(Area(x + 20, y + 60, 22, 22), agent, true);
        f.text(Area(x + 50, y + 55, 208, 32), agent, -15, WHITE);
        f.card(Area(x + 266, y + 55, 202, 32), 10, TRACK, BORDER_1);
        for (index, label) in ["编辑内容", "审阅全文"].into_iter().enumerate() {
            let read = index == 1;
            let a = Area(x + 268 + 99 * index as i32, y + 57, 99, 28);
            if preview == read {
                f.card(a, 8, THUMB, BORDER_2);
                f.center(a, label, -13, WHITE);
            } else {
                f.center(a, label, 13, FAINT);
                f.hit(a, change_mode(read));
            }
        }

        f.card(Area(x + 16, y + 97, W - 32, 54), 11, WARN_BG, WARN_BD);
        f.glyph(Area(x + 29, y + 114, 20, 20), "shield", WARN_FG);
        f.text(
            Area(x + 60, y + 102, W - 88, 22),
            "这是独立会话，原对话不会收到这条消息。",
            -13,
            WARN_FG,
        );
        f.text(
            Area(x + 60, y + 124, W - 88, 20),
            "仅发送下方正文。请移除敏感内容，核对智能体和目录。",
            12,
            WHITE,
        );

        if preview {
            let body = self.drafts.get(&self.page).map_or("", String::as_str);
            let document = review_document(agent, self.selected_cwd(), body);
            f.card(Area(x + 16, y + 162, W - 32, 218), 12, TILE, BORDER_2);
            f.detail = Some((Area(x + 30, y + 175, W - 60, 192), document));
            f.outlined_button(
                Area(x + 16, y + 394, 98, 36),
                "返回编辑",
                WHITE,
                BTN,
                BORDER_2,
                change_mode(false),
            );
            f.text(
                Area(x + 126, y + 394, 178, 36),
                "将使用已登录账号的额度",
                12,
                FAINT,
            );
            f.button(
                Area(x + 315, y + 394, 153, 36),
                "确认新建并发送…",
                ON_PRIMARY,
                PRIMARY,
                Cmd::Send(self.page.clone()),
            );
        } else {
            // Switching the destination keeps the current draft. Once the
            // preview is visible the destination is fixed until the next edit.
            f.card(Area(x + 16, y + 161, W - 32, 32), 10, TRACK, BORDER_1);
            for (index, name) in AGENTS.into_iter().enumerate() {
                let a = Area(x + 18 + index as i32 * 112, y + 163, 112, 28);
                if agent == name {
                    f.card(a, 8, THUMB, BORDER_2);
                    f.center(a, name, -13, WHITE);
                } else if provider(&self.snapshot, name)["canStart"] == true {
                    f.center(a, name, 13, SKY_FG);
                    f.hit(a, Cmd::StartWith(name));
                } else {
                    f.center(a, name, 13, MUTED);
                }
            }
            let path = self.selected_cwd();
            f.card(Area(x + 16, y + 201, W - 148, 48), 10, TILE, BORDER_1);
            let title = if path.is_empty() {
                "请选择工作目录"
            } else {
                path
            };
            f.detail = Some((Area(x + 27, y + 206, W - 170, 38), title.to_owned()));
            f.outlined_button(
                Area(x + 360, y + 208, 108, 34),
                "选择目录…",
                SKY_FG,
                SKY_BG,
                SKY_BD,
                Cmd::Browse,
            );
            f.card(Area(x + 16, y + 258, W - 32, 122), 12, INPUT, BORDER_2);
            f.input = Some(Area(x + 29, y + 268, W - 58, 102));
            f.outlined_button(
                Area(x + 16, y + 394, 98, 36),
                "返回对话",
                WHITE,
                BTN,
                BORDER_2,
                Cmd::Back,
            );
            f.text(
                Area(x + 126, y + 394, 190, 36),
                "Shift + Enter 换行",
                12,
                FAINT,
            );
            f.button(
                Area(x + 334, y + 394, 134, 36),
                "审阅全文  →",
                ON_PRIMARY,
                PRIMARY,
                change_mode(true),
            );
        }
    }
}

#[test]
fn preview_keeps_the_exact_payload_separate_from_its_destination() {
    let body = "**原文**\r\n\r\n  - 🌏 保留空格  \r\n";
    let preview = review_document("Antigravity", r"D:\工作区", body);
    assert_eq!(preview.split_once("发送全文\r\n").unwrap().1, body);
    assert_ne!(preview, review_document("Codex", r"D:\工作区", body));
    assert_ne!(preview, review_document("Antigravity", r"D:\其他", body));
}
