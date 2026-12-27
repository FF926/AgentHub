//! Native Rich Edit tab stops for compact tables. Switch to labelled rows when
//! columns would wrap independently. Retain a single selectable transcript
//! and remap styled runs without ever parsing rendered separator characters.
use super::*;

type Cell = [usize; 2];
type Table = Vec<Vec<Cell>>;
pub(super) const LABEL: u32 = 512;
pub(super) const HEADER: u32 = 1024;

pub(super) struct Tabs {
    pub start: i32,
    pub body: i32,
    pub end: i32,
    pub stops: Vec<i32>,
    pub stacked: bool,
    pub ordinal: usize,
}

// Read the original cell offsets, never the display's em dashes, line breaks,
// repeated headings or padding. One Markdown reply may contain several tables.
pub(super) fn fields(md: &Value, ordinal: usize) -> Option<TableSnapshot> {
    let table: Table = serde::Deserialize::deserialize(md.get("tables")?.get(ordinal)?).ok()?;
    let text: Vec<_> = s(md, "text").encode_utf16().collect();
    if !valid(&table, &text, 0) { return None; }
    let links = links::parse(md, &text);
    let mut cells = Vec::new();
    let rows = table.iter().enumerate().map(|(i, row)| {
        row.iter().enumerate().map(|(j, &[a, b])| {
            let first = links.partition_point(|l| l.start < a as i32);
            for link in &links[first..] {
                if link.end > b as i32 { break; }
                cells.push((i, j, links::Link {
                    start: link.start - a as i32,
                    end: link.end - a as i32,
                    ..link.clone()
                }));
            }
            String::from_utf16_lossy(&text[a..b])
        }).collect()
    }).collect();
    Some(TableSnapshot { rows, links: cells })
}

pub(super) fn tsv(rows: &[Vec<String>]) -> String {
    rows.iter().map(|row| row.iter().map(|value| {
        if value.contains(['\t', '\r', '\n', '"']) {
            format!("\"{}\"", value.replace('"', "\"\""))
        } else {
            value.to_owned()
        }
    }).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n")
}

fn valid(rows: &Table, text: &[u16], mut cursor: usize) -> bool {
    let Some(head) = rows.first() else { return false };
    let boundary = |i| i <= text.len() && !matches!(text.get(i), Some(0xdc00..=0xdfff));
    for row in rows {
        if row.is_empty() || row.len() != head.len() {
            return false;
        }
        for &[a, b] in row {
            if a < cursor || b < a || !boundary(a) || !boundary(b) {
                return false;
            }
            cursor = b;
        }
    }
    true
}

// Logical widths use an upper allowance for font fallback, plus a gutter.
// U+0009 and hard breaks inside cells require a stacked layout.
fn stops(rows: &Table, text: &[u16], available: i32) -> Option<Vec<i32>> {
    let cols = rows[0].len();
    if cols > 6 {
        return None;
    }
    let mut widths = vec![24; cols];
    for row in rows {
        for (width, &[a, b]) in widths.iter_mut().zip(row) {
            let mut needed = 0;
            for &u in &text[a..b] {
                needed += match u {
                    9 | 10 | 13 => return None,
                    32 => 5,
                    48..=57 | 97..=108 | 110..=118 | 120..=122 => 9,
                    33..=126 => 13,
                    0xdc00..=0xdfff => 4,
                    _ => 15,
                };
            }
            *width = (*width).max(needed);
        }
    }
    let remaining = available - 18 - widths.iter().sum::<i32>();
    let gap = remaining / cols.saturating_sub(1).max(1) as i32;
    if remaining < 0 || (cols > 1 && gap < 14) {
        return None;
    }
    let mut left = 0;
    Some(widths.iter().take(cols - 1).map(|w| {
        left += w + gap.min(80);
        left * 15 // 1/96 inch to twips
    }).collect())
}

#[derive(Default)]
struct Output<'a> {
    text: Vec<u16>,
    marks: Vec<Mark>,
    tabs: Vec<Tabs>,
    source_links: &'a [links::Link],
    mapped: Vec<links::Link>,
}

impl Output<'_> {
    // Map from the exact substring we emit, never by searching a label.
    // Stacked rows repeat header cells, so one source can have several spans.
    fn map_links(&mut self, a: usize, b: usize) {
        let shift = self.text.len() as i32 - a as i32;
        let first = self.source_links.partition_point(|link| link.start < a as i32);
        for link in &self.source_links[first..] {
            if link.end > b as i32 || self.mapped.len() >= links::MAX_LINKS { break }
            self.mapped.push(links::Link {
                start: link.start + shift, end: link.end + shift, ..link.clone()
            });
        }
    }

    fn write(&mut self, value: &[u16], style: u32) {
        let start = self.text.len() as i32;
        self.text.extend_from_slice(value);
        let end = self.text.len() as i32;
        if start == end || style == 0 { return }
        if let Some(last) = self.marks.last_mut().filter(|m|m.end==start && m.style==style) {
            last.end = end;
        } else {
            self.marks.push(Mark { start, end, style });
        }
    }

    fn copy(&mut self, text: &[u16], marks: &[Mark], [a,b]: Cell, extra: u32) {
        self.map_links(a, b);
        let mut cursor = a;
        let first = marks.partition_point(|m|m.end as usize <= a);
        for m in &marks[first..] {
            let start = (m.start as usize).max(cursor);
            if start >= b {break}
            let end = (m.end as usize).min(b);
            if end <= start {continue}
            self.write(&text[cursor..start], extra);
            self.write(&text[start..end], m.style | extra);
            cursor = end;
        }
        self.write(&text[cursor..b], extra);
    }

    fn table(&mut self, rows: &Table, text: &[u16], marks: &[Mark], width: i32) -> bool {
        let start = self.text.len() as i32;
        let fit = stops(rows, text, width - 60);
        if fit.is_none() {self.text.push(13)}
        let body = self.text.len() as i32;
        let ordinal = self.tabs.len();
        if let Some(stops) = fit.or_else(|| stops(rows, text, width)) {
            for (i,row) in rows.iter().enumerate() {
                if i > 0 {self.text.push(13)}
                let style = if i==0 {HEADER} else {0};
                for (j,&cell) in row.iter().enumerate() {
                    if j>0 {self.text.push(9)}
                    if cell[0]==cell[1] {
                        self.write(&[0x2014], LABEL);
                    } else {
                        self.copy(text, marks, cell, style);
                    }
                }
            }
            self.tabs.push(Tabs { start, body, end: self.text.len() as i32, stops, stacked: false, ordinal });
        } else {
            let head = &rows[0];
            // Avoid unbounded expansion when a very long heading is repeated.
            let repeated = head.iter().map(|[a,b]|b-a+4).sum::<usize>()
                .saturating_mul(rows.len().saturating_sub(1));
            if self.text.len().saturating_add(repeated)>65536 {return false}
            let data = if rows.len()==1 { &rows[..] } else { &rows[1..] };
            for (i,row) in data.iter().enumerate() {
                if i>0 { self.text.extend([13,13]); }
                for (j,&cell) in row.iter().enumerate() {
                    if j>0 { self.text.push(13); }
                    if rows.len()>1 {
                        let [a,b] = head[j];
                        if a==b {
                            self.write(&format!("第 {} 列", j+1).encode_utf16().collect::<Vec<_>>(), LABEL);
                        } else {
                            self.map_links(a, b);
                            self.write(&text[a..b], LABEL);
                        }
                        self.text.push(0x2002);
                    }
                    if cell[0]==cell[1] {
                        self.write(&[0x2014], LABEL);
                    } else {
                        self.copy(text, marks, cell, u32::from(j==0));
                    }
                }
            }
            self.tabs.push(Tabs { start, body, end: self.text.len() as i32, stops: vec![], stacked: true, ordinal });
        }
        true
    }
}

// On malformed metadata, keep the ordinary shared Markdown rendering intact.
pub(super) fn reflow(
    md: &Value, width: i32, text: &mut Vec<u16>, base: usize,
    marks: &mut Vec<Mark>, first: usize, tabs: &mut Vec<Tabs>,
    links: &mut Vec<links::Link>,
) {
    let Some(data) = md.get("tables") else {return};
    let Ok(tables) = <Vec<Table> as serde::Deserialize>::deserialize(data) else {return};
    let body = &text[base..];
    let local: Vec<_> = marks[first..].iter().map(|m| Mark {
        start: m.start-base as i32, end: m.end-base as i32, style: m.style,
    }).collect();
    let mut result = Output {source_links: links, ..Default::default()};
    let mut cursor = 0;
    for table in tables {
        if !valid(&table, body, cursor) {return}
        result.copy(body, &local, [cursor,table[0][0][0]], 0);
        if !result.table(&table, body, &local, width) {return}
        cursor = table.last().unwrap().last().unwrap()[1];
    }
    result.copy(body, &local, [cursor,body.len()], 0);
    if result.text.len()>65536 {return}
    text.truncate(base);
    text.extend(result.text);
    marks.truncate(first);
    for mut m in result.marks {
        if marks.len() >= 3072 {break}
        m.start += base as i32;
        m.end += base as i32;
        marks.push(m);
    }
    for mut t in result.tabs {
        if tabs.len() >= 1024 {break}
        t.start += base as i32;
        t.body += base as i32;
        t.end += base as i32;
        tabs.push(t);
    }
    *links = result.mapped;
}
