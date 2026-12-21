use super::*;
fn list(n: usize) -> Browser {
    let mut b = Browser::default();
    for id in 0..n {
        b.index.entries.push(Entry {
            slug: format!("pet-{id}"),
            name: format!("宠物 {id}"),
            author: "图集".into(),
            category: id % 3 + 1,
            search: format!("pet-{id} 宠物 {id} 图集"),
            installed: None,
        });
    }
    b.filter();
    b
}
#[test]
fn extra_pets_keep_scroll_position_and_respect_the_active_filter() {
    let mut b = list(40);
    b.category = 2;
    b.filter();
    b.scroll(98., false);
    let first = b.visible().next();
    b.append_community(list(60).index.entries);
    assert_eq!(b.index.entries.len(), 60);
    assert_eq!(b.matches.len(), 20);
    assert_eq!(b.visible().next(), first);
    assert!(b.matches.iter().all(|id| id % 3 == 1));
}
#[test]
fn viewport_scrolls_by_pixels_and_discards_invisible_work() {
    let mut b = list(1_000);
    assert_eq!(b.visible().count(), 6);
    assert!(b.needed(0, Purpose::Thumb));
    assert!(!b.needed(6, Purpose::Thumb));
    b.scroll(2.5 * ROW as f64, false);
    assert_eq!(b.visible().count(), 7);
    assert_eq!(b.visible().next(), Some((2, TOP - 32)));
    assert!(!b.needed(0, Purpose::Thumb));
    assert!(b.needed(8, Purpose::Thumb));
    b.scroll(1e8, false);
    assert_eq!(b.visible().last(), Some((999, TOP + HEIGHT - ROW)));
    b.category = 2;
    b.query = "宠物 7".into();
    b.filter();
    assert_eq!(b.offset, 0.);
    assert!(b.matches.contains(&7));
    assert!(b.matches.iter().all(|id| id % 3 == 1));
    b.query = "无此作者".into();
    b.filter();
    assert_eq!(b.visible().count(), 0);
    assert!(b.handle().is_none());
}
#[test]
fn visible_hits_do_not_cover_the_search_tabs_or_footer() {
    let mut b = list(16);
    b.scroll(32., false);
    for d in [72, 96, 144, 192] {
        let mut f = Frame::with_size(d, 664, 562, Area(0, 0, 1, 1), None);
        view::paint(&mut f, &b);
        for (area, action) in &f.hits {
            if matches!(action, Cmd::Preference("gallery", INSPECT..)) {
                assert!(area.1 >= TOP && area.1 + area.3 <= TOP + HEIGHT);
            }
            let hit = f
                .at(px(d, area.0 + area.2 / 2), px(d, area.1 + area.3 / 2))
                .unwrap();
            assert!(f.hits[hit].1 == *action);
        }
        for id in [1, 10, 11, 12, 13, INSPECT + 2, GET + 2] {
            assert!(f
                .hits
                .iter()
                .any(|(_, c)| *c == Cmd::Preference("gallery", id)));
        }
    }
}
#[test]
fn thumbnail_cache_is_bounded_and_stops_polling() {
    let mut b = list(6);
    let bytes = Arc::new(vec![1; 1024 * 1024]);
    for index in (0..80).rev() {
        b.remember(Thumbnail {
            index,
            bytes: Some(bytes.clone()),
            icon: vec![1],
        });
    }
    assert_eq!(b.thumbs.len(), CACHE_COUNT);
    assert_eq!(b.thumbs.iter().filter(|t| t.bytes.is_some()).count(), 16);
    assert!(b.thumb(0).unwrap().bytes.is_some());
    assert_eq!(b.interval(), None);
    b.inspect(Some(1));
    assert!(!b.needed(0, Purpose::Thumb));
    assert!(b.needed(1, Purpose::Inspect));
    b.inspect(None);
    assert!(!b.needed(1, Purpose::Inspect));
}
#[test]
fn sparse_detail_only_offers_actions_that_can_be_played() {
    let mut b = list(1);
    b.inspect(Some(0));
    let mut pixels = vec![0; 768 * 864 * 4];
    pixels[4 * 768 * 96 * 3 + 3] = 255;
    pixels[4 * 768 * 96 * 8 + 3] = 255;
    let frames = SheetFrames::scan(&pixels);
    b.action = frames.first();
    b.sheet = Some(Sheet { frames, pixels });
    let mut f = Frame::with_size(96, 664, 562, Area(0, 0, 1, 1), None);
    view::paint(&mut f, &b);
    for id in 20..29 {
        assert_eq!(
            f.hits
                .iter()
                .any(|(_, c)| *c == Cmd::Preference("gallery", id)),
            matches!(id, 23 | 28)
        );
    }
    assert_eq!(b.action, 3);
    assert!(f
        .hits
        .iter()
        .any(|(_, c)| *c == Cmd::Preference("gallery", 5)));
}
