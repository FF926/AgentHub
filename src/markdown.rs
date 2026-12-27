//! Native chat formatting for AppKit and RichEdit. Styling and optional link
//! targets have separate UTF-16 ranges. No HTML renderer or resource loader.
mod links;
pub use links::valid_chat_target;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, TextMergeStream};
use serde_json::{json, Value};

const BOLD: u16 = 1;
const ITALIC: u16 = 2;
const INLINE: u16 = 4;
const BLOCK: u16 = 8;
const HEADING: u16 = 16;
const LINK: u16 = 32;
const QUOTE: u16 = 64;
const STRIKE: u16 = 128;
const TABLE: u16 = 256;

// History messages are capped at 8192 characters. Guard other callers too,
// including small inputs that expand to many table cells or native format calls.
const MAX_BYTES: usize = 64 * 1024;
const MAX_SPANS: usize = 256;
const MAX_LINKS: usize = 128;

#[derive(serde::Serialize)]
struct Link {
    start: usize,
    len: usize,
    kind: &'static str,
    target: String,
}

struct Span {
    start: usize,
    len: usize,
    style: u16,
}

#[derive(Default)]
struct Document {
    text: String,
    units: usize,
    spans: Vec<Span>,
    links: Vec<Link>,
    target_budget: usize,
    gap: usize,
    // Each cell points into the same UTF-16 text as the formatting runs.
    // End offsets are exclusive and omit separators and alignment padding.
    tables: Vec<Vec<Vec<[usize; 2]>>>,
    cell_count: usize,
}

// Native fonts differ in the width of fallback glyphs. Align short tables
// approximately in monospace cells. For wide/dense tables keep the separator
// without padding so the native control can wrap on a narrow screen.
#[derive(Default)]
struct Columns {
    index: usize,
    start: usize,
    start_units: usize,
    rows: Vec<Vec<[usize; 2]>>,
    widths: [usize; 8],
    cells: Vec<(usize, usize, usize, usize)>,
}
impl Columns {
    fn record(&mut self, doc: &Document) {
        if let Some(row) = self.rows.last_mut() {
            row.push([self.start_units, doc.units]);
        }
        if self.index < self.widths.len() && self.cells.len() <= 128 {
            let width = doc.text[self.start..]
                .trim_start_matches('\n')
                .chars()
                .map(|c| if c >= '\u{2e80}' { 2 } else { 1 })
                .sum();
            self.widths[self.index] = self.widths[self.index].max(width);
            self.cells
                .push((doc.text.len(), doc.units, self.index, width));
        }
        self.index += 1;
    }
    fn align(&mut self, doc: &mut Document) {
        if self.cells.len() > 128
            || self.index > self.widths.len()
            || self.widths.iter().sum::<usize>() + self.index.saturating_sub(1) * 3 > 48
        {
            return;
        }
        let mut shift = 0;
        for (range, &(_, _, col, width)) in self.rows.iter_mut().flatten().zip(&self.cells) {
            range[0] += shift;
            range[1] += shift;
            if col + 1 < self.index {
                shift += self.widths[col] - width;
            }
        }
        for &(byte, units, col, width) in self.cells.iter().rev() {
            let pad = self.widths[col] - width;
            if col + 1 == self.index || pad == 0 {
                continue;
            }
            doc.text.insert_str(byte, &" ".repeat(pad));
            doc.units += pad;
            for link in doc.links.iter_mut().rev().take_while(|l| l.start >= units) {
                link.start += pad;
            }
            // Attach padding to the next separator's style, not to the
            // preceding bold, link or code. UTF-16 positions shift with it.
            for run in doc.spans.iter_mut().rev() {
                if run.start > units {
                    run.start += pad;
                } else {
                    if run.start + run.len > units {
                        run.len += pad;
                    }
                    break;
                }
            }
        }
    }
}

impl Document {
    fn begin_link(&mut self, raw: &str, cwd: &str) -> Option<Link> {
        if self.links.len() >= MAX_LINKS || self.target_budget == 0 {
            return None;
        }
        let (kind, target) = links::resolve(raw, cwd)?;
        if target.len() > self.target_budget {
            return None;
        }
        self.target_budget -= target.len();
        self.flush_gap();
        Some(Link {
            start: self.units,
            len: 0,
            kind,
            target,
        })
    }

    fn end_link(&mut self, mut link: Link) {
        link.len = self.units - link.start;
        if link.len != 0 {
            self.links.push(link);
        }
    }

    fn prose(&mut self, s: &str, style: u16) {
        let mut prev = 0;
        for (start, end) in links::bare_urls(s) {
            self.push(&s[prev..start], style);
            let raw = &s[start..end];
            if let Some(link) = self.begin_link(raw, "") {
                self.push(raw, style | LINK);
                self.end_link(link);
            } else {
                self.push(raw, style);
            }
            prev = end;
        }
        self.push(&s[prev..], style);
    }
    // Defer block separators so there is neither a leading nor a trailing gap.
    fn line(&mut self, lines: usize) {
        self.gap = self.gap.max(lines);
    }
    fn flush_gap(&mut self) {
        if !self.text.is_empty() && self.gap > 0 {
            let have = self
                .text
                .as_bytes()
                .iter()
                .rev()
                .take(self.gap)
                .take_while(|b| **b == b'\n')
                .count();
            for _ in have..self.gap {
                self.text.push('\n');
                self.units += 1;
            }
        }
        self.gap = 0;
    }
    fn push(&mut self, s: &str, style: u16) {
        if s.is_empty() {
            return;
        }
        self.flush_gap();
        let start = self.units;
        self.text.push_str(s);
        self.units += s.encode_utf16().count();
        if style != 0 {
            let len = self.units - start;
            if let Some(last) = self
                .spans
                .last_mut()
                .filter(|r| r.style == style && r.start + r.len == start)
            {
                last.len += len;
            } else {
                self.spans.push(Span { start, len, style });
            }
        }
    }
    fn finish(mut self) -> Value {
        // A fenced code block can end with LF. Trim only those trailing LFs
        // and shorten its style run by exactly the same number of UTF-16 units.
        let end = self.text.trim_end_matches('\n').len();
        let units = self.units - (self.text.len() - end);
        self.text.truncate(end);
        let runs: Vec<_> = self
            .spans
            .into_iter()
            .filter(|r| r.start < units)
            .map(|r| json!({"start": r.start, "len": r.len.min(units-r.start), "style": r.style}))
            .collect();
        let mut result = json!({"text":self.text,"runs":runs});
        if !self.tables.is_empty() {
            result["tables"] = json!(self.tables);
        }
        if !self.links.is_empty() {
            result["links"] = json!(self.links);
        }
        result
    }
}

/// Style bits are shared by both native renderers. Preserve literal plain
/// messages (including Windows paths) when there are no Markdown constructs.
pub fn markdown(raw: &str) -> Value {
    markdown_in(raw, "", MAX_BYTES)
}

pub(crate) fn markdown_in(raw: &str, cwd: &str, budget: usize) -> Value {
    let cut = raw.floor_char_boundary(MAX_BYTES.min(raw.len()));
    let text = raw[..cut]
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\0', "�");
    if cut < raw.len() {
        return json!({"text":format!("{text}…"),"runs":[]});
    }
    let plain = || json!({"text":text,"runs":[]});
    let flags = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let make_doc = || Document {
        target_budget: budget.min(MAX_BYTES),
        ..Document::default()
    };
    let mut doc = make_doc();
    let mut lists = Vec::new();
    let mut stack = Vec::new();
    let mut style = 0;
    let mut formatted = false;
    let mut link = None;
    let mut in_link = false;
    let mut images = 0usize;
    let mut table = Columns::default();
    let mut item_start = false;
    // Delay the dot until the next text, so a task marker can replace it.
    let mut bullet = false;
    for (i, event) in TextMergeStream::new(Parser::new_ext(&text, flags)).enumerate() {
        if i >= 16384
            || stack.len() > 32
            || doc.text.len() > MAX_BYTES
            || doc.spans.len() > MAX_SPANS
        {
            return plain();
        }
        if bullet && !matches!(event, Event::Start(Tag::Paragraph)) {
            if !matches!(event, Event::TaskListMarker(_)) {
                doc.push("• ", style);
            }
            bullet = false;
        }
        // A tight list omits Paragraph events between its text and a nested
        // block. Keep the nested block on its own line in that case.
        if !lists.is_empty()
            && !item_start
            && matches!(
                event,
                Event::Start(
                    Tag::CodeBlock(_)
                        | Tag::Heading { .. }
                        | Tag::Table(_)
                        | Tag::BlockQuote(_)
                        | Tag::HtmlBlock
                )
            )
        {
            doc.line(1);
        }
        item_start = matches!(event, Event::Start(Tag::Item));
        match event {
            Event::Start(tag) => {
                stack.push(style);
                formatted |= !matches!(tag, Tag::Paragraph);
                match tag {
                    Tag::Heading { .. } => style |= HEADING | BOLD,
                    Tag::Emphasis => style |= ITALIC,
                    Tag::Strong => style |= BOLD,
                    Tag::Strikethrough => style |= STRIKE,
                    Tag::CodeBlock(_) => style |= BLOCK,
                    Tag::Link { dest_url, .. } => {
                        if images == 0 {
                            in_link = true;
                            link = doc.begin_link(&dest_url, cwd);
                            if link.is_some() {
                                style |= LINK;
                            }
                        }
                    }
                    Tag::Image { .. } => {
                        images += 1;
                        doc.push("〔图片〕", style);
                    }
                    Tag::BlockQuote(_) => {
                        style |= QUOTE;
                        doc.push("▎", style);
                    }
                    Tag::List(start) => lists.push(start),
                    Tag::Item => {
                        doc.line(1);
                        for _ in 1..lists.len() {
                            doc.push("  ", style);
                        }
                        if let Some(Some(num)) = lists.last_mut() {
                            doc.push(&format!("{num}. "), style);
                            *num = num.saturating_add(1);
                        } else {
                            bullet = true;
                        }
                    }
                    Tag::Table(_) => {
                        table = Columns::default();
                        style |= TABLE;
                    }
                    Tag::TableHead | Tag::TableRow => {
                        if matches!(tag, Tag::TableHead) {
                            style |= BOLD;
                        }
                        table.index = 0;
                        table.rows.push(Vec::new());
                    }
                    Tag::TableCell => {
                        doc.flush_gap();
                        if table.index > 0 {
                            doc.push(" │ ", style);
                        }
                        table.start = doc.text.len();
                        table.start_units = doc.units;
                    }
                    _ => {}
                }
            }
            Event::End(end) => {
                style = stack.pop().unwrap_or_default();
                match end {
                    TagEnd::Image => images -= 1,
                    TagEnd::Link if images == 0 => {
                        in_link = false;
                        if let Some(link) = link.take() {
                            doc.end_link(link);
                        }
                    }
                    TagEnd::TableCell => table.record(&doc),
                    TagEnd::Table => {
                        table.align(&mut doc);
                        // Bound the size of the optional wire metadata. Clients
                        // can still read the text when the budget is exhausted.
                        doc.cell_count += table.rows.iter().map(Vec::len).sum::<usize>();
                        if doc.cell_count <= 2048 {
                            doc.tables.push(std::mem::take(&mut table.rows));
                        }
                    }
                    TagEnd::List(_) => {
                        lists.pop();
                        doc.line(1);
                    }
                    TagEnd::Paragraph if lists.is_empty() => doc.line(2),
                    TagEnd::Heading(_)
                    | TagEnd::Paragraph
                    | TagEnd::Item
                    | TagEnd::BlockQuote(_)
                    | TagEnd::CodeBlock
                    | TagEnd::TableHead
                    | TagEnd::TableRow
                    | TagEnd::HtmlBlock => doc.line(1),
                    _ => {}
                }
            }
            Event::Code(s) => {
                formatted = true;
                doc.push(&s, style | INLINE);
            }
            Event::Text(s) if !in_link && images == 0 && style & BLOCK == 0 => doc.prose(&s, style),
            Event::Text(s) => doc.push(&s, style),
            Event::TaskListMarker(done) => doc.push(if done { "☑ " } else { "☐ " }, style),
            Event::Rule => {
                formatted = true;
                doc.push("────────", style);
                doc.line(1);
            }
            Event::SoftBreak | Event::HardBreak => doc.line(1),
            // Keep HTML visible as inert literal text.
            Event::Html(s) | Event::InlineHtml(s) => {
                formatted = true;
                if matches!(s.as_ref(), "<br>" | "<br/>" | "<br />") {
                    doc.line(1);
                } else {
                    doc.push(&s, style | INLINE);
                }
            }
            _ => {}
        }
    }
    if !formatted {
        // CommonMark may have unescaped unrelated paths or normalized spaces.
        // Apply bare links to the literal source instead of changing those bytes.
        if doc.links.is_empty() {
            return plain();
        }
        doc = make_doc();
        doc.prose(&text, 0);
    }
    if doc.text.trim().is_empty() || doc.spans.len() > MAX_SPANS || doc.text.len() > MAX_BYTES {
        plain()
    } else {
        doc.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styles(value: &Value) -> Vec<(String, u64)> {
        let text: Vec<_> = value["text"].as_str().unwrap().encode_utf16().collect();
        let mut end = 0;
        value["runs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let start = r["start"].as_u64().unwrap() as usize;
                let len = r["len"].as_u64().unwrap() as usize;
                assert!(start >= end && len > 0);
                end = start + len;
                (
                    String::from_utf16(&text[start..end]).unwrap(),
                    r["style"].as_u64().unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn mixed_styles_align_on_both_native_clients() {
        let v = markdown("# 海洋 🌍\r\n\r\n👩‍💻 **已完成 *复核* ✅** 和 ~~旧版~~ `λ`");
        assert_eq!(v["text"], "海洋 🌍\n👩‍💻 已完成 复核 ✅ 和 旧版 λ");
        assert_eq!(
            styles(&v),
            vec![
                ("海洋 🌍".into(), 17),
                ("已完成 ".into(), 1),
                ("复核".into(), 3),
                (" ✅".into(), 1),
                ("旧版".into(), 128),
                ("λ".into(), 4)
            ]
        );
    }
    #[test]
    fn lists_quotes_and_code_preserve_order() {
        let v=markdown("3. 开始\n4. 结束\n\n- [x] 已完成\n- [ ] 待复核\n  - 子任务\n\n> 摘要\n\n~~~rust\n  let s = \"**原样**\";\n\n  run();\n~~~");
        let out = v["text"].as_str().unwrap();
        assert!(out.contains("3. 开始\n4. 结束\n☑ 已完成\n☐ 待复核\n  • 子任务"));
        let runs = styles(&v);
        assert!(runs.contains(&("▎摘要".into(), 64)));
        assert_eq!(
            runs.last().unwrap(),
            &("  let s = \"**原样**\";\n\n  run();".into(), 8)
        );
    }
    #[test]
    fn table_heading_and_inert_links() {
        let v=markdown("|项目|状态|\n|:---|---:|\n|卫星|**正常**|\n\n[本机](file://server/secrets) ![远景](https://invalid/img)");
        assert_eq!(v["text"], "项目 │ 状态\n卫星 │ 正常\n本机 〔图片〕远景");
        let runs = styles(&v);
        assert!(runs.contains(&("项目 │ 状态".into(), 257)));
        assert!(runs.contains(&("正常".into(), 257)));
        assert!(v.get("links").is_none());
        assert!(!runs.iter().any(|(_, style)| style & 32 != 0));
        assert!(!v.to_string().contains("https://"));
    }
    #[test]
    fn link_ranges_survive_styles_adjacent_targets_and_table_padding() {
        let v = markdown("🌍 [甲**乙**](https://ex.org/a)[丙][ref]\n\n|名|资料|\n|---|---|\n|[🌏](https://ex.org/c)|[报告](https://ex.org/d)|\n|卫星组|[来源][ref]|\n\n[ref]: https://ex.org/b");
        let plain = v["text"]
            .as_str()
            .unwrap()
            .encode_utf16()
            .collect::<Vec<_>>();
        let links = v["links"].as_array().unwrap();
        assert_eq!(links.len(), 5, "{v}");
        for (link, (label, path)) in links.iter().zip([
            ("甲乙", "a"),
            ("丙", "b"),
            ("🌏", "c"),
            ("报告", "d"),
            ("来源", "b"),
        ]) {
            let start = link["start"].as_u64().unwrap() as usize;
            let len = link["len"].as_u64().unwrap() as usize;
            assert_eq!(
                String::from_utf16(&plain[start..start + len]).unwrap(),
                label
            );
            assert_eq!(link["kind"], "web");
            assert_eq!(link["target"], format!("https://ex.org/{path}"));
        }
        assert!(styles(&v).contains(&("乙".into(), 33)));
    }
    #[test]
    fn bare_urls_preserve_plain_text_and_skip_code_markup_and_images() {
        let raw = r"D:\目录\_abc 参见：https://ex.org/a_b_(c)?x=1&y=2，或（http://ex.org/湖区）。";
        let v = markdown(raw);
        assert_eq!(v["text"], raw);
        assert_eq!(
            styles(&v),
            vec![
                ("https://ex.org/a_b_(c)?x=1&y=2".into(), 32),
                ("http://ex.org/湖区".into(), 32)
            ]
        );
        let v = markdown("**文档** <https://ex.org/a>。 https://ex.org/b.\n\n`https://ex.org/c` [https://ex.org](javascript:alert) ![https://ex.org/d](https://ex.org/image)\n\n~~~\nhttps://ex.org/e\n~~~\n\n<a href=\"https://ex.org/f\">HTML</a>");
        assert_eq!(v["links"].as_array().unwrap().len(), 2, "{v}");
        assert_eq!(v["links"][0]["target"], "https://ex.org/a");
        assert_eq!(v["links"][1]["target"], "https://ex.org/b");
    }
    #[test]
    fn link_metadata_is_bounded_and_rejected_links_have_no_action_style() {
        let cwd = if cfg!(windows) {
            "D:/project"
        } else {
            "/project"
        };
        let v = markdown_in(
            "[本机](./src/main.rs#L5) [越界](../README.md) [代码](javascript:alert(1))",
            cwd,
            MAX_BYTES,
        );
        assert_eq!(v["links"][0]["kind"], "file");
        assert!(valid_chat_target(
            "file",
            v["links"][0]["target"].as_str().unwrap()
        ));
        assert_eq!(styles(&v), vec![("本机".into(), 32)]);
        let raw = format!("{}\n\n[ref]: https://ex.org/a", "[a][ref]".repeat(200));
        assert_eq!(markdown(&raw)["links"].as_array().unwrap().len(), MAX_LINKS);
        assert_eq!(
            markdown_in(&raw, cwd, 32)["links"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let inert = markdown_in(&raw, cwd, 0);
        assert!(inert.get("links").is_none() && styles(&inert).is_empty());
    }
    #[test]
    fn table_padding_preserves_emoji_and_styles_after_the_table() {
        let v = markdown("|名称|数据|\n|---|---|\n|**A**|*🌏*|\n|卫星组|正常|\n\n**结束**");
        assert_eq!(v["text"], "名称   │ 数据\nA      │ 🌏\n卫星组 │ 正常\n结束");
        let runs = styles(&v);
        assert!(runs.contains(&("A".into(), 257)));
        assert!(runs.contains(&("🌏".into(), 258)));
        assert!(runs.contains(&("结束".into(), 1)));
    }
    #[test]
    fn table_empty_first_cell_keeps_its_own_padding() {
        let v = markdown("|ID|值|\n|---|---|\n| |A|\n|1|B|");
        assert_eq!(v["text"], "ID │ 值\n   │ A\n1  │ B");
        assert_eq!(styles(&v).len(), 3);
    }
    #[test]
    fn nested_fence_starts_on_a_new_line() {
        let v = markdown("- 安装步骤\n  ~~~bash\n  npm install\n  ~~~\n- 验证");
        assert_eq!(v["text"], "• 安装步骤\nnpm install\n• 验证");
        assert_eq!(styles(&v), vec![("npm install\n".into(), 8)]);
    }
    #[test]
    fn cell_ranges_exclude_padding_and_keep_utf16_content() {
        let m = markdown("之前🌏\n\n|城市|备注|\n|---|---|\n|**A**|a │ b|\n|杭州湾|🌐<br>已核实|\n||空|\n\n结尾\n\n|a|b|\n|---|---|\n|1|2|");
        let text: Vec<u16> = m["text"].as_str().unwrap().encode_utf16().collect();
        let cell = |t: usize, row: usize, col: usize| {
            let r = &m["tables"][t][row][col];
            let start = r[0].as_u64().unwrap() as usize;
            let end = r[1].as_u64().unwrap() as usize;
            String::from_utf16(&text[start..end]).unwrap()
        };
        assert_eq!(cell(0, 0, 0), "城市");
        assert_eq!(cell(0, 1, 0), "A");
        assert_eq!(cell(0, 1, 1), "a │ b");
        assert_eq!(cell(0, 2, 1), "🌐\n已核实");
        assert_eq!(cell(0, 3, 0), "");
        assert_eq!(cell(1, 1, 1), "2");
    }
    #[test]
    fn raw_and_complex_input_have_bounded_fallback() {
        let raw = r"D:\01_Code\工作\(a)\folder\_test & foo_bar 2 * 3";
        assert_eq!(markdown(raw), json!({"text":raw,"runs":[]}));
        let parts = "**a** c ".repeat(300);
        assert_eq!(markdown(&parts), json!({"text":parts,"runs":[]}));
        let huge = markdown(&"地图🌏".repeat(MAX_BYTES));
        assert!(huge["text"].as_str().unwrap().len() <= MAX_BYTES + 3);
        assert!(styles(&huge).is_empty());
    }
}
