#[path = "../src/windows/outline.rs"]
mod outline;

#[test]
fn opaque_bands_and_glass_edges_tile_the_exact_same_rounding() {
    for dpi in [72, 96, 120, 144, 168, 192, 240, 288, 480] {
        let px = |val: i32| (val * dpi + 48) / 96;
        for (w, h, r) in [
            (44, 44, 22),
            (321, 44, 22),
            (56, 194, 28),
            (482, 65, 20),
            (3, 48, 20),
            (4, 1, 20),
            (0, 0, 20),
        ] {
            let (w, h, r) = (px(w), px(h), px(r));
            let (w, h, r) = (w, h, r.min(w / 2).min(h / 2));
            let mut bands = vec![false; (w * h) as usize];
            let mut glass = vec![0u8; (w * h) as usize];
            outline::rounded(
                w,
                h,
                r,
                |x, y| {
                    for j in y..h - y {
                        bands[(j * w + x) as usize..((j + 1) * w - x) as usize].fill(true);
                    }
                },
                |x, y, a| {
                    let idx = (y * w + x) as usize;
                    assert_eq!(glass[idx], 0);
                    glass[idx] = a;
                },
            );
            if r >= 3 {
                assert!(glass.iter().any(|&x| x > 5 && x < 250));
                assert_eq!(glass[0], 0);
            }
            for i in 0..bands.len() {
                let (x, y) = (i as i32 % w, i as i32 / w);
                assert!(!(bands[i] && glass[i] != 0));
                let coverage = if bands[i] { 255 } else { glass[i] };
                let dx = (r - x.min(w - x - 1)) as f32 - 0.5;
                let dy = (r - y.min(h - y - 1)) as f32 - 0.5;
                let expected = if dx < 0. || dy < 0. {
                    255
                } else {
                    ((r as f32 + 0.5 - (dx * dx + dy * dy).sqrt()) * 255.).round() as u8
                };
                assert_eq!(coverage, expected, "DPI {dpi}, ({x},{y}) in {w}x{h}");
            }
        }
    }
}

#[test]
fn soft_edges_have_no_opaque_matte_or_color_leak() {
    assert_eq!(outline::premultiply(0xff8040, 0), 0);
    assert_eq!(outline::premultiply(0xff8040, 128), 0x80804020);
    assert_eq!(outline::premultiply(0xff8040, 255), 0xffff8040);
}
