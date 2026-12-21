use super::*;

const BLUE: u32 = RESOLVED | 0x0a84ff;
const SECTION: [&str; 4] = ["全部", "人物", "生物", "物品"];
fn cmd(i: usize) -> Cmd {
    Cmd::Preference("gallery", i)
}
fn clipped(Area(x, y, w, h): Area) -> Option<Area> {
    let start = y.max(TOP);
    let end = (y + h).min(TOP + HEIGHT);
    (end - start >= 8).then_some(Area(x, start, w, end - start))
}
fn author(e: &Entry) -> String {
    format!("来自 {}", e.author)
}
fn get(f: &mut Frame, b: &Browser, i: usize, area: Area, detail: bool) {
    let entry = &b.index.entries[i];
    let installed = entry.installed.as_ref();
    let selected = installed.is_some_and(|p| Some(&p.path) == playback::selection().1.as_ref());
    let busy = b.fetching == Some(i);
    let label = if busy {
        "获取中…"
    } else if b.errors.contains(&i) {
        "重试"
    } else if selected && !detail {
        "使用中"
    } else if installed.is_some() {
        "使用"
    } else {
        "获取"
    };
    let ink = if busy {
        FAINT
    } else if selected && !detail {
        MINT
    } else {
        WHITE
    };
    f.fill(area, area.3 / 2, mix(TILE, WHITE, 0.075));
    f.center(area, label, -12, ink);
    if b.fetching.is_none() && (!selected || detail) {
        if let Some(a) = clipped(area) {
            f.hit(a, cmd(GET + i))
        }
    }
}
fn detail(f: &mut Frame, b: &Browser, i: usize) {
    let e = &b.index.entries[i];
    f.button(Area(198, 62, 66, 28), "‹ 返回", SKY, TILE, cmd(2));
    f.center(Area(268, 60, 286, 32), &e.name, -16, WHITE);
    f.center(Area(202, 103, 426, 26), author(e), 13, FAINT);
    if b.errors.contains(&i) {
        f.button(
            Area(325, 253, 178, 32),
            "预览失败，点击重试",
            SKY,
            TILE,
            cmd(6),
        );
    } else if let Some(sheet) = &b.sheet {
        if let Some(tile) = sheet.frames.tile(&sheet.pixels, b.action, b.frame) {
            f.ops.push(Op::Sprite(Area(326, 138, 176, 176), tile))
        }
        let mut pos = 0;
        for (row, name) in playback::SHEET_ACTIONS.iter().enumerate() {
            if !sheet.frames.has(row) {
                continue;
            }
            let area = Area(205 + pos % 5 * 85, 329 + pos / 5 * 37, 80, 30);
            f.button(
                area,
                *name,
                if row == b.action { ON_COLOR } else { WHITE },
                if row == b.action { BLUE } else { BTN },
                cmd(20 + row),
            );
            pos += 1;
        }
        let a = Area(205, 418, 424, 38);
        f.fill(a, 10, BTN);
        f.text(Area(219, 418, 280, 38), "将当前动作设为空闲动作", 13, WHITE);
        f.fill(
            Area(577, 427, 39, 20),
            10,
            if b.pin { BLUE } else { SELECTED },
        );
        f.fill(
            Area(if b.pin { 598 } else { 579 }, 429, 16, 16),
            8,
            ON_COLOR,
        );
        f.hit(a, cmd(5));
        get(f, b, i, Area(352, 479, 128, 34), true);
    } else {
        f.center(Area(213, 240, 404, 32), "正在加载动作…", 13, FAINT);
    }
}
pub(super) fn paint(f: &mut Frame, b: &Browser) {
    let panel = mix(BASE, TILE, 0.72);
    f.fill(Area(180, 55, 472, 498), 16, panel);
    if let Some(i) = b.inspect {
        detail(f, b, i);
    } else {
        for (i, y) in b.visible() {
            let e = &b.index.entries[i];
            let icon = Area(195, y + 8, 46, 47);
            f.fill(icon, 9, mix(panel, WHITE, 0.055));
            if let Some(thumb) = b.thumb(i) {
                f.ops
                    .push(Op::Sprite(Area(196, y + 9, 44, 45), thumb.icon.clone()));
            } else {
                f.glyph(Area(207, y + 20, 22, 22), "pet", mix(panel, WHITE, 0.24));
            }
            f.text(Area(253, y + 9, 294, 23), &e.name, -14, WHITE);
            f.text(Area(253, y + 32, 294, 21), author(e), 12, FAINT);
            if let Some(a) = clipped(Area(190, y + 1, 362, ROW - 2)) {
                f.hit(a, cmd(INSPECT + i));
            }
            get(f, b, i, Area(561, y + 17, 72, 28), false);
            f.fill(Area(252, y + ROW - 1, 381, 1), 0, mix(panel, WHITE, 0.075));
        }
        // Clip partial rows at both ends without scaling their sprites or
        // moving their text baselines. Hit bounds above use the same viewport.
        f.fill(Area(185, 56, 453, TOP - 56), 0, panel);
        f.fill(Area(185, TOP + HEIGHT, 453, 10), 0, panel);
        f.fill(Area(185, 553, 453, 9), 0, BASE);
        if let Some(a) = b.handle() {
            f.fill(a, 2, mix(panel, WHITE, 0.26))
        }
        f.text(Area(195, 60, 258, 32), "浏览宠物", -16, WHITE);
        f.fill(Area(194, 96, 444, 30), 8, search::BACKGROUND);
        f.glyph(Area(201, 102, 17, 17), "search", FAINT);
        if !b.query.is_empty() {
            f.glyph(Area(614, 102, 17, 17), "close", FAINT);
            f.hit(Area(609, 97, 28, 28), cmd(4));
        }
        f.fill(Area(194, 132, 444, 29), 8, BTN);
        for (i, label) in SECTION.iter().enumerate() {
            let a = Area(196 + i as i32 * 110, 134, 110, 25);
            let current = i == b.category;
            if current {
                f.fill(a, 7, BLUE);
            }
            f.center(
                a,
                *label,
                if current { -13 } else { 13 },
                if current { ON_COLOR } else { FAINT },
            );
            f.hit(a, cmd(10 + i));
        }
        if b.failed {
            f.button(
                Area(296, 294, 240, 34),
                "宠物库加载失败，点击重试",
                SKY,
                BTN,
                cmd(3),
            )
        } else if b.matches.is_empty() {
            f.center(
                Area(197, 293, 438, 35),
                if b.index.entries.is_empty() {
                    "正在加载宠物…"
                } else {
                    "没有找到匹配的宠物"
                },
                14,
                FAINT,
            );
        }
    }
    let done = Area(574, 62, 64, 28);
    f.fill(done, 8, BLUE);
    f.center(done, "完成", -13, ON_COLOR);
    f.hit(done, cmd(1));
}
