use super::*;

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
    let other_busy = b.fetching.is_some() && !busy;
    let label = if busy {
        "安装中…"
    } else if b.errors.contains(&i) {
        "重试"
    } else if selected && !detail {
        "使用中"
    } else if detail && selected {
        "应用设置"
    } else if installed.is_some() {
        "使用"
    } else if detail {
        "安装并使用"
    } else {
        "安装"
    };
    if busy || other_busy {
        f.card(area, area.3 / 2, NEUTRAL_BG, NEUTRAL_BD);
    } else if selected && !detail {
        f.card(area, area.3 / 2, ALLOW_BG, ALLOW_BD);
    } else {
        f.card(area, area.3 / 2, SKY_BG, SKY_BD);
    }
    f.center(
        area,
        label,
        -12,
        if busy || other_busy {
            MUTED
        } else if selected && !detail {
            ALLOW_FG
        } else {
            SKY_FG
        },
    );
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
    f.center(Area(202, 96, 426, 26), author(e), 13, FAINT);
    f.card(Area(197, 129, 438, 188), 14, super::super::TRACK, BORDER_1);
    f.fill(Area(331, 139, 168, 168), 84, mix(super::super::TRACK, SKY, 0.08));
    if b.errors.contains(&i) {
        f.button(
            Area(325, 207, 178, 32),
            "预览失败，点击重试",
            SKY,
            TILE,
            cmd(6),
        );
    } else if let Some(sheet) = &b.sheet {
        if let Some(tile) = sheet.frames.tile(&sheet.pixels, b.action, b.frame) {
            f.ops.push(Op::Sprite(Area(327, 135, 176, 176), tile))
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
                if row == b.action { SKY } else { WHITE },
                BTN,
                cmd(20 + row),
            );
            pos += 1;
        }
        let a = Area(205, 418, 424, 38);
        f.card(a, 10, BTN, BORDER_1);
        f.text(Area(219, 418, 280, 38), "将当前动作设为空闲动作", 13, WHITE);
        if b.pin {
            f.card(Area(577, 427, 39, 20), 10, MINT, ALLOW_BD);
            f.fill(Area(598, 429, 16, 16), 8, ON_COLOR);
        } else {
            f.card(Area(577, 427, 39, 20), 10, SWITCH_OFF, BORDER_2);
            f.fill(Area(579, 429, 16, 16), 8, FAINT);
        }
        f.hit(a, cmd(5));
        get(f, b, i, Area(343, 476, 144, 36), true);
    } else {
        f.center(Area(213, 207, 404, 32), "正在加载动作…", 13, FAINT);
    }
}
pub(super) fn paint(f: &mut Frame, b: &Browser) {
    let panel = TILE;
    f.card(Area(180, 55, 472, 498), 14, panel, BORDER_1);
    if let Some(i) = b.inspect {
        detail(f, b, i);
    } else {
        for (i, y) in b.visible() {
            let e = &b.index.entries[i];
            let icon = Area(195, y + 8, 46, 47);
            f.card(icon, 9, ICON_WELL, BORDER_1);
            if let Some(thumb) = b.thumb(i) {
                f.ops
                    .push(Op::Sprite(Area(196, y + 9, 44, 45), thumb.icon.clone()));
            } else {
                f.glyph(Area(207, y + 20, 22, 22), "pet", MUTED);
            }
            f.text(Area(253, y + 9, 228, 23), &e.name, -14, WHITE);
            f.text(Area(253, y + 32, 228, 21), author(e), 12, FAINT);
            if let Some(category) = SECTION.get(e.category).filter(|_| e.category != 0) {
                f.chip(Area(490, y + 20, 48, 21), *category, FAINT, NEUTRAL_BG, NEUTRAL_BD);
            }
            if let Some(a) = clipped(Area(190, y + 1, 362, ROW - 2)) {
                f.hit(a, cmd(INSPECT + i));
            }
            get(f, b, i, Area(561, y + 17, 72, 28), false);
            f.fill(Area(252, y + ROW - 1, 381, 1), 0, BORDER_SOFT);
        }
        // Clip partial rows at both ends without scaling their sprites or
        // moving their text baselines. Hit bounds above use the same viewport.
        f.fill(Area(185, 56, 453, TOP - 56), 0, panel);
        f.fill(Area(185, TOP + HEIGHT, 453, 10), 0, panel);
        f.fill(Area(185, 553, 453, 9), 0, BASE);
        f.stroke(Area(180, 55, 472, 498), 14, BORDER_1);
        if let Some(a) = b.handle() {
            f.fill(a, 2, BORDER_2)
        }
        f.text(Area(195, 60, 94, 32), "社区图库", -16, WHITE);
        if !b.index.entries.is_empty() {
            f.text(Area(286, 60, 282, 32),
                format!("{} 个结果  ·  安装后自动启用", b.matches.len()), 12, FAINT);
        }
        f.card(Area(194, 96, 444, 30), 9, search::BACKGROUND, BORDER_2);
        f.glyph(Area(201, 102, 17, 17), "search", FAINT);
        if !b.query.is_empty() {
            f.glyph(Area(614, 102, 17, 17), "close", FAINT);
            f.hit(Area(609, 97, 28, 28), cmd(4));
        }
        f.card(Area(194, 132, 444, 29), 9, super::super::TRACK, BORDER_1);
        for (i, label) in SECTION.iter().enumerate() {
            let a = Area(196 + i as i32 * 110, 134, 110, 25);
            let current = i == b.category;
            if current {
                f.card(a, 7, THUMB, BORDER_2);
            }
            f.center(
                a,
                *label,
                if current { -13 } else { 13 },
                if current { WHITE } else { FAINT },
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
    f.fill(done, 8, PRIMARY);
    f.center(done, "完成", -13, ON_PRIMARY);
    f.hit(done, cmd(1));
}
