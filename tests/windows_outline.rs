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

#[test]
fn watertight_shell_raster_matches_for_all_six_forms_with_meniscus() {
    use outline::{raster_shell, split_quad_mid, ShellBox, ShellForm};

    // Verify exact de Casteljau midpoint split lies strictly on the quadratic curve at t=0.5.
    let sp = split_quad_mid((24.0, 200.0), (120.0, 208.0), (216.0, 200.0));
    assert!((sp.mid.0 - 120.0).abs() < 1e-4);
    assert!((sp.mid.1 - 204.0).abs() < 1e-4);
    assert!((sp.m0.0 - 72.0).abs() < 1e-4 && (sp.m0.1 - 204.0).abs() < 1e-4);
    assert!((sp.m1.0 - 168.0).abs() < 1e-4 && (sp.m1.1 - 204.0).abs() < 1e-4);

    for form in [
        ShellForm::Notch,
        ShellForm::TopFloat,
        ShellForm::FreeFloat,
        ShellForm::Left,
        ShellForm::Right,
        ShellForm::Bottom,
    ] {
        let shell = ShellBox {
            form,
            x0: 32.0,
            y0: 32.0,
            w: 180.0,
            h: 120.0,
            r: 24.0,
            ear: if form.has_ears() { 20.0 } else { 0.0 },
            bow: 6.0,
        };
        let (sw, sh) = (260, 200);
        let mut solid = vec![false; (sw * sh) as usize];
        let mut aa = vec![0u8; (sw * sh) as usize];
        raster_shell(
            &shell,
            sw,
            sh,
            |y, x0, x1| {
                for x in x0..x1 {
                    solid[(y * sw + x) as usize] = true;
                }
            },
            |x, y, a| {
                aa[(y * sw + x) as usize] = a;
            },
        );
        for i in 0..solid.len() {
            assert!(!(solid[i] && aa[i] != 0), "AA pixel must not overlap solid HRGN for {form:?}");
        }
        // Center must be solid; boundary must have anti-aliased fractional samples.
        assert!(solid[(92 * sw + 122) as usize], "center missing for {form:?}");
        assert!(aa.iter().any(|&a| (1..=254).contains(&a)), "no AA edge for {form:?}");
    }
}

#[test]
fn de_casteljau_silk_rim_paths_meet_symmetrically_and_fade_to_zero_before_settle() {
    use outline::{paint_silk_rim, rim_half_paths, ShellBox, ShellForm, SilkRimParams};

    for form in [
        ShellForm::Notch,
        ShellForm::TopFloat,
        ShellForm::FreeFloat,
        ShellForm::Left,
        ShellForm::Right,
        ShellForm::Bottom,
    ] {
        let shell = ShellBox {
            form,
            x0: 28.0,
            y0: 28.0,
            w: 180.0,
            h: 120.0,
            r: 24.0,
            ear: if form.has_ears() { 20.0 } else { 0.0 },
            bow: 7.5,
        };
        let (a, b) = rim_half_paths(&shell);
        assert!((a.total_len() - b.total_len()).abs() < 0.5, "asymmetric path len for {form:?}");
        let (a0, b0, wall) = match form {
            ShellForm::Notch => ((8., 28.), (228., 28.), Some((118, 28))),
            ShellForm::Bottom => ((8., 148.), (228., 148.), Some((118, 148))),
            ShellForm::Left => ((28., 8.), (28., 168.), Some((28, 88))),
            ShellForm::Right => ((208., 8.), (208., 168.), Some((208, 88))),
            _ => ((118., 28.), (118., 28.), None),
        };
        assert_eq!(a.points[0], (a0.0, a0.1, 0.));
        assert_eq!(b.points[0], (b0.0, b0.1, 0.));
        let ae = a.points.last().unwrap();
        let be = b.points.last().unwrap();
        assert!((ae.0 - be.0).abs() < 1e-3 && (ae.1 - be.1).abs() < 1e-3);

        // Mid-transition paints luminous 3-layer filament; p>=0.94 paints strictly zero pixels.
        let (sw, sh) = (240, 180);
        let mut mid_buf = vec![0u32; (sw * sh) as usize];
        if let Some((x, y)) = wall {
            for expand in [true, false] {
                for flow_t in [0.02, 0.11, 0.35, 0.5, 0.7, 0.86, 0.93] {
                    mid_buf.fill(0);
                    paint_silk_rim(&mut mid_buf, sw, sh, &shell, &SilkRimParams {
                        scale: 1., flow_t, expand, env_alpha: 1.35, width_mult: 1.,
                        aura_rgb: 0x6E8BFF, glow_rgb: 0x38BDF8, core_rgb: 0xE0F2FE,
                    });
                    assert_eq!(mid_buf[(y * sw + x) as usize], 0, "{form:?} {expand} {flow_t}");
                }
            }
            mid_buf.fill(0);
        }
        paint_silk_rim(
            &mut mid_buf,
            sw,
            sh,
            &shell,
            &SilkRimParams {
                scale: 1.0,
                flow_t: 0.45,
                expand: true,
                env_alpha: 1.35,
                width_mult: 1.0,
                aura_rgb: 0x6E8BFF,
                glow_rgb: 0x38BDF8,
                core_rgb: 0xE0F2FE,
            },
        );
        let lit = mid_buf.iter().filter(|&&p| (p >> 24) > 0).count();
        assert!(lit > 40, "expected silk filament pixels for {form:?}, got {lit}");

        let mut end_buf = vec![0u32; (sw * sh) as usize];
        paint_silk_rim(
            &mut end_buf,
            sw,
            sh,
            &shell,
            &SilkRimParams {
                scale: 1.0,
                flow_t: 0.94,
                expand: true,
                env_alpha: 1.35,
                width_mult: 1.0,
                aura_rgb: 0x6E8BFF,
                glow_rgb: 0x38BDF8,
                core_rgb: 0xE0F2FE,
            },
        );
        assert!(end_buf.iter().all(|&p| p == 0), "tail flash leaked at p=0.94 for {form:?}");
    }
}
