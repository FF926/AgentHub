use super::*;

fn assistant(src: &str) -> Value {
    json!({"role":"assistant","text":src,"md":agenthub::markdown(src)})
}

#[test]
fn menu_preserves_the_domain_and_suffix_and_escapes_accelerators() {
    let url = format!("https://example.org/{}?a=1&b=2", "数".repeat(90));
    let label = menu_address(&url);
    assert!(label.starts_with("https://example.org/数"));
    assert!(label.contains('…'));
    assert!(label.ends_with("?a=1&&b=2"));
    assert_eq!(label.chars().count(), 96);
    assert_eq!(menu_address("A&B"), "A&&B");
}

#[test]
fn only_valid_destinations_and_whole_utf16_labels_are_interactive() {
    let md = json!({"text":"🌏地址文档", "runs":[], "links":[
        {"start":0,"len":1,"kind":"web","target":"https://bad.example/"},
        {"start":1,"len":1,"kind":"web","target":"https://bad.example/"},
        {"start":2,"len":2,"kind":"web","target":"javascript:alert(0)"},
        {"start":2,"len":2,"kind":"web","target":"https://good.example/"},
        {"start":3,"len":2,"kind":"web","target":"https://overlap.example/"},
        {"start":4,"len":2,"kind":"file","target":"README.md"},
        {"start":4,"len":3,"kind":"web","target":"https://bad.example/"},
        {"start":4,"len":2,"kind":"file","target":r"D:\demo\README.md"}
    ]});
    let mut row = json!({"role":"assistant","text":"plain","md":md});
    let render =
        |row: &Value, rich, source| project(std::slice::from_ref(row), &[], rich, source, 400, 0).4;
    let links = render(&row, true, false);
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].target.as_ref(), "https://good.example/");
    assert_eq!(links[1].target.as_ref(), r"D:\demo\README.md");
    assert!(render(&row, false, false).is_empty());
    assert!(render(&row, true, true).is_empty());
    row["role"] = json!("user");
    assert!(render(&row, true, false).is_empty());
}

#[test]
fn folds_and_stacked_table_headers_preserve_link_offsets_with_repeated_labels() {
    let rows = [
        assistant("[进展](https://example.org/0)"),
        assistant("🌏 [同名](https://example.org/1)\n\n|[标头](https://example.org/2)|位置|\n|---|---|\n|[同名](https://example.org/3)|地点 A|\n|[同名](https://example.org/4)|地点 B|\n\n[后文](https://example.org/5)")
    ];
    let folded = project(&rows, &[], true, false, 420, 0);
    assert_eq!(folded.4.len(), 5);
    let key = folded.1[0].fold.unwrap();
    for (width, ids) in [
        (420, vec![0, 1, 2, 3, 4, 5]),
        (80, vec![0, 1, 2, 3, 2, 4, 5]),
    ] {
        let (text, _, _, tables, links) = project(&rows, &[key], true, false, width, 0);
        assert_eq!(tables[0].stacked, width == 80);
        assert_eq!(links.len(), ids.len());
        for (link, id) in links.iter().zip(ids) {
            let label = String::from_utf16(&text[link.start as usize..link.end as usize]).unwrap();
            assert_eq!(label, ["进展", "同名", "标头", "同名", "同名", "后文"][id]);
            assert_eq!(link.target.as_ref(), format!("https://example.org/{id}"));
        }
    }
}

// A hidden RichEdit dispatches genuine pointer messages. Consume only the
// requests, without entering an App loop or launching any external program.
#[test]
fn native_links_ignore_drags_margins_source_and_stale_requests() {
    let src = "🌏 [说明](D:/project/README.md) · [Markdown](https://commonmark.org/)\n\n|状态|页面|\n|---|---|\n|完成|[文档](https://example.org/)|";
    let row = json!({"id":"chat","request":"initial","history":[assistant(src)]});
    let key = target(&row);
    unsafe {
        let host = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            800,
            800,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!host.is_null());
        let mut chat = Chat::create(host);
        let font = draw::font(96, 14);
        for dpi in [96, 120, 144, 192] {
            let show = |chat: &mut Chat, owner: Option<&Target>| {
                assert!(chat.show(
                    Area(0, 0, 390, 350),
                    dpi,
                    font,
                    &key.id,
                    history(&row),
                    "Codex",
                    Avatar::Agent,
                    0,
                    None,
                    owner
                ))
            };
            show(&mut chat, Some(&key));
            let hwnd = chat.hwnd;
            let post = |msg, w, x: i32, y: i32| {
                SendMessageW(hwnd, msg, w, (x | (y << 16)) as isize);
            };
            let mut last = POINT::default();
            for i in 0..3 {
                let link = current(i, &key, &row).unwrap();
                let a = char_point(hwnd, link.start);
                let b = char_point(hwnd, link.end);
                let point = POINT {
                    x: (a.x + b.x) / 2,
                    y: a.y + px(dpi, 8),
                };
                last = point;
                assert_eq!(index_at(hwnd, point), Some(i), "{dpi} dpi, link {i}");
                for x in [a.x - 2, b.x + 2] {
                    assert_eq!(index_at(hwnd, POINT { x, ..point }), None);
                }
                post(WM_LBUTTONDOWN, 1, point.x, point.y);
                post(WM_LBUTTONUP, 0, point.x, point.y);
                assert_eq!(PENDING_LINK.take(), Some((i, false)), "click {dpi} {i}");
                post(WM_RBUTTONDOWN, 2, point.x, point.y);
                post(WM_RBUTTONUP, 0, point.x, point.y);
                assert_eq!(PENDING_LINK.take(), Some((i, true)), "context {dpi} {i}");
                post(WM_LBUTTONDOWN, 1, point.x, point.y);
                post(WM_MOUSEMOVE, 1, point.x + px(dpi, 20), point.y);
                post(WM_LBUTTONUP, 0, point.x, point.y);
                assert_eq!(PENDING_LINK.take(), None, "drag {dpi} {i}");
                chat.select(0, 0);
            }
            let mut changed = row.clone();
            changed["historyLoading"] = json!(true);
            assert!(current(0, &key, &changed).is_none());
            changed["historyLoading"] = json!(false);
            changed["request"] = json!("next");
            assert!(current(0, &key, &changed).is_none());
            changed["request"] = json!(key.request);
            changed["history"][0]["md"]["links"][0]["target"] = json!(r"D:\other.md");
            assert!(current(0, &key, &changed).is_none());
            show(&mut chat, None);
            assert_eq!(index_at(hwnd, last), None);
            chat.source = true;
            show(&mut chat, Some(&key));
            assert_eq!(index_at(hwnd, last), None);
            chat.source = false;
        }
        chat.hide();
        DestroyWindow(host);
        DeleteObject(font);
    }
}
