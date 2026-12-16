//! Native chat formatting for AppKit and RichEdit. The only output is LF text
//! and disjoint UTF-16 spans. No HTML renderer, resource loader or link action.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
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
    gap: usize,
}

// Native fonts differ in the width of fallback glyphs. Align short tables
// approximately in monospace cells. For wide/dense tables keep the separator
// without padding so the native control can wrap on a narrow screen.
#[derive(Default)]
struct Columns {
    index: usize,
    start: usize,
    widths: [usize; 8],
    cells: Vec<(usize, usize, usize, usize)>,
}
impl Columns {
    fn record(&mut self, doc: &Document) {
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
    fn align(&self, doc: &mut Document) {
        if self.cells.len() > 128
            || self.index > self.widths.len()
            || self.widths.iter().sum::<usize>() + self.index.saturating_sub(1) * 3 > 48
        {
            return;
        }
        for &(byte, units, col, width) in self.cells.iter().rev() {
            let pad = self.widths[col] - width;
            if col + 1 == self.index || pad == 0 {
                continue;
            }
            doc.text.insert_str(byte, &" ".repeat(pad));
            doc.units += pad;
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
        json!({"text":self.text,"runs":runs})
    }
}

/// Style bits are shared by both native renderers. Preserve literal plain
/// messages (including Windows paths) when there are no Markdown constructs.
pub fn markdown(raw: &str) -> Value {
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
    let mut doc = Document::default();
    let mut lists = Vec::new();
    let mut stack = Vec::new();
    let mut style = 0;
    let mut formatted = false;
    let mut table = Columns::default();
    let mut item_start = false;
    // Delay the dot until the next text, so a task marker can replace it.
    let mut bullet = false;
    for (i, event) in Parser::new_ext(&text, flags).enumerate() {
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
                    Tag::Link { .. } => style |= LINK,
                    Tag::Image { .. } => doc.push("〔图片〕", style),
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
                    }
                    Tag::TableCell => {
                        doc.flush_gap();
                        if table.index > 0 {
                            doc.push(" │ ", style);
                        }
                        table.start = doc.text.len();
                    }
                    _ => {}
                }
            }
            Event::End(end) => {
                style = stack.pop().unwrap_or_default();
                match end {
                    TagEnd::TableCell => table.record(&doc),
                    TagEnd::Table => table.align(&mut doc),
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
            Event::Text(s) => doc.push(&s, style),
            Event::TaskListMarker(done) => doc.push(if done { "☑ " } else { "☐ " }, style),
            Event::Rule => {
                formatted = true;
                doc.push("────────", style);
                doc.line(1);
            }
            Event::SoftBreak | Event::HardBreak => doc.line(1),
            // HTML stays visible as inert literal text. Link destinations and
            // image URLs intentionally never become clickable attributes.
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
    if !formatted
        || doc.text.trim().is_empty()
        || doc.spans.len() > MAX_SPANS
        || doc.text.len() > MAX_BYTES
    {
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
        let v=markdown("|项目|状态|\n|:---|---:|\n|卫星|**正常**|\n\n[本机](file:///secrets) ![远景](https://invalid/img)");
        assert_eq!(v["text"], "项目 │ 状态\n卫星 │ 正常\n本机 〔图片〕远景");
        let runs = styles(&v);
        assert!(runs.contains(&("项目 │ 状态".into(), 257)));
        assert!(runs.contains(&("正常".into(), 257)));
        assert!(runs.contains(&("本机".into(), 32)));
        assert!(!v.to_string().contains("https://"));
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
