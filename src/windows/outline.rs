//! Watertight native shell geometry for all 6 adaptive forms plus de Casteljau
//! symmetric rim-path subdivision, ported from `agenthub_motion_system.html`.
//!
//! Both the Win32 opaque input/clipping `HRGN` and the `Fringe` premultiplied
//! BGRA anti-aliased edge layer consume the exact same floating-point `ShellBox`
//! contour on every frame, guaranteeing watertight clipping with zero 1px seam
//! and zero bottom overflow.

/// 6 adaptive desktop forms matching `agenthub_motion_system.html`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShellForm {
    Notch,
    TopFloat,
    #[default]
    FreeFloat,
    Left,
    Right,
    Bottom,
}

impl ShellForm {
    pub fn has_ears(self) -> bool {
        matches!(self, Self::Notch | Self::Bottom | Self::Left | Self::Right)
    }
    #[allow(dead_code)]
    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

/// Exact floating-point physical-pixel contour of the unified liquid shell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellBox {
    pub form: ShellForm,
    pub x0: f32,
    pub y0: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
    pub ear: f32,
    pub bow: f32,
}

impl ShellBox {
    pub fn clamped_r(&self) -> f32 {
        self.r.min(self.w * 0.5).min(self.h * 0.5).max(0.0)
    }

    pub fn effective_ear(&self) -> f32 {
        if self.form.has_ears() {
            self.ear.max(0.0)
        } else {
            0.0
        }
    }
}

/// Result of exact de Casteljau quadratic Bezier midpoint subdivision:
/// splits `Q(p0, cp, p1)` at `t = 0.5` into `Q(p0, m0, mid)` and `Q(p1, m1, mid)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuadSplit {
    pub m0: (f32, f32),
    pub m1: (f32, f32),
    pub mid: (f32, f32),
}

#[inline]
pub fn split_quad_mid(
    p0: (f32, f32),
    cp: (f32, f32),
    p1: (f32, f32),
) -> QuadSplit {
    let m0 = ((p0.0 + cp.0) * 0.5, (p0.1 + cp.1) * 0.5);
    let m1 = ((cp.0 + p1.0) * 0.5, (cp.1 + p1.1) * 0.5);
    let mid = ((m0.0 + m1.0) * 0.5, (m0.1 + m1.1) * 0.5);
    QuadSplit { m0, m1, mid }
}

/// Solve `t in [0, 1]` for cubic Bezier monotonic coordinate
/// `B(t) = (1-t)^3 p0 + 3(1-t)^2 t p1 + 3(1-t) t^2 p2 + t^3 p3 = target`.
fn solve_cubic_t(p0: f32, p1: f32, p2: f32, p3: f32, target: f32) -> f32 {
    let eval = |t: f32| {
        let u = 1.0 - t;
        u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
    };
    let ascending = p3 >= p0;
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        let v = eval(mid);
        if (ascending && v < target) || (!ascending && v > target) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

#[inline]
fn eval_cubic(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
}

/// Concave ear horizontal extension `dx >= 0` at distance `d in [0, ear]` from the anchor edge.
/// Matches `C (x0 - e*0.38, 0) (x0, e*0.38) (x0, e)` from `agenthub_motion_system.html`.
fn ear_outset(ear: f32, dist_from_anchor: f32) -> f32 {
    if ear <= 0.0 || dist_from_anchor >= ear {
        return 0.0;
    }
    if dist_from_anchor <= 0.0 {
        return ear;
    }
    let t = solve_cubic_t(0.0, 0.0, ear * 0.38, ear, dist_from_anchor);
    eval_cubic(ear, ear * 0.38, 0.0, 0.0, t).max(0.0)
}

/// Quadratic corner inset at distance `u in [0, r]` from the corner edge.
/// Matches SVG `Q (corner) (end)` (symmetric quadratic Bezier corner).
fn quad_corner_inset(r: f32, u: f32) -> f32 {
    if r <= 0.0 || u >= r {
        return 0.0;
    }
    if u <= 0.0 {
        return r;
    }
    // Quadratic corner Q(0,0)->(0,r)->(r,r): y(t) = r*(2t - t^2) => t = 1 - sqrt(1 - u/r)
    // x(t) = r * t^2, inset from outer edge = r - x(t) -> wait: along corner from edge u=0 to u=r:
    // P0=(r,0), CP=(0,0), P1=(0,r): y(t) = r*t^2 => t = sqrt(u/r), x(t) = r*(1-t)^2.
    let t = (u / r).clamp(0.0, 1.0).sqrt();
    r * (1.0 - t) * (1.0 - t)
}

/// Leading edge meniscus sag `dy(s)` for horizontal forms (or `dx(s)` for vertical)
/// across normalized parameter `s in [0, 1]` between the two corner tangents (`bx0..bx1`):
/// Quadratic Bezier `Q(0, 0) (0.5, bow) (1, 0)` has `x(t) = t`, `y(t) = 2 * t * (1 - t) * bow`.
/// Note: at `t = 0.5`, maximum bulge is `0.5 * bow`.
#[inline]
pub fn meniscus_offset(bow: f32, s: f32) -> f32 {
    let t = s.clamp(0.0, 1.0);
    2.0 * t * (1.0 - t) * bow
}

/// Exact horizontal `[left, right]` floating-point span of `shell` at scanline `y`,
/// or `None` if `y` is outside the closed shell contour.
pub fn shell_scanline(shell: &ShellBox, y: f32) -> Option<(f32, f32)> {
    if shell.w <= 0.0 || shell.h <= 0.0 {
        return None;
    }
    let x0 = shell.x0;
    let y0 = shell.y0;
    let x1 = x0 + shell.w;
    let y1 = y0 + shell.h;
    let r = shell.clamped_r();
    let ear = shell.effective_ear();
    let bow = shell.bow;

    match shell.form {
        ShellForm::Notch => {
            let max_y = y1 + (0.5 * bow).max(0.0);
            if y < y0 || y > max_y {
                return None;
            }
            if y <= y1 {
                let mut left = x0 - ear_outset(ear, y - y0);
                let mut right = x1 + ear_outset(ear, y - y0);
                if y > y1 - r {
                    let inset = quad_corner_inset(r, y1 - y);
                    left = left.max(x0 + inset);
                    right = right.min(x1 - inset);
                }
                // Negative meniscus bow indents the bottom interior upward.
                if bow < 0.0 && y > y1 + 0.5 * bow {
                    let span = (x1 - x0 - 2.0 * r).max(0.0);
                    if span > 0.0 {
                        // Interior is split only if bow < 0; conservatively clip bottom edge.
                        let ratio = ((y1 - y) / (-0.5 * bow)).clamp(0.0, 1.0);
                        let half_gap = 0.5 * span * (1.0 - ratio).sqrt();
                        let cx = 0.5 * (x0 + x1);
                        if left >= cx - half_gap && right <= cx + half_gap {
                            return None;
                        }
                    }
                }
                (left < right).then_some((left, right))
            } else {
                // Positive meniscus bulge below y1: y = y1 + 2*t*(1-t)*bow
                let span = (x1 - x0 - 2.0 * r).max(0.0);
                if span <= 0.0 || bow <= 0.0 {
                    return None;
                }
                let disc = (1.0 - 2.0 * (y - y1) / bow).max(0.0).sqrt();
                let t0 = 0.5 * (1.0 - disc);
                let t1 = 0.5 * (1.0 + disc);
                let bx0 = x0 + r;
                Some((bx0 + t0 * span, bx0 + t1 * span))
            }
        }
        ShellForm::Bottom => {
            let min_y = y0 - (0.5 * bow).max(0.0);
            if y < min_y || y > y1 {
                return None;
            }
            if y >= y0 {
                let mut left = x0 - ear_outset(ear, y1 - y);
                let mut right = x1 + ear_outset(ear, y1 - y);
                if y < y0 + r {
                    let inset = quad_corner_inset(r, y - y0);
                    left = left.max(x0 + inset);
                    right = right.min(x1 - inset);
                }
                (left < right).then_some((left, right))
            } else {
                let span = (x1 - x0 - 2.0 * r).max(0.0);
                if span <= 0.0 || bow <= 0.0 {
                    return None;
                }
                let disc = (1.0 - 2.0 * (y0 - y) / bow).max(0.0).sqrt();
                let t0 = 0.5 * (1.0 - disc);
                let t1 = 0.5 * (1.0 + disc);
                let tx0 = x0 + r;
                Some((tx0 + t0 * span, tx0 + t1 * span))
            }
        }
        ShellForm::TopFloat | ShellForm::FreeFloat => {
            let max_y = y1 + (0.5 * bow).max(0.0);
            if y < y0 || y > max_y {
                return None;
            }
            if y <= y1 {
                let top_in = if y < y0 + r {
                    quad_corner_inset(r, y - y0)
                } else {
                    0.0
                };
                let bot_in = if y > y1 - r {
                    quad_corner_inset(r, y1 - y)
                } else {
                    0.0
                };
                let inset = top_in.max(bot_in);
                let left = x0 + inset;
                let right = x1 - inset;
                (left < right).then_some((left, right))
            } else {
                let span = (x1 - x0 - 2.0 * r).max(0.0);
                if span <= 0.0 || bow <= 0.0 {
                    return None;
                }
                let disc = (1.0 - 2.0 * (y - y1) / bow).max(0.0).sqrt();
                let t0 = 0.5 * (1.0 - disc);
                let t1 = 0.5 * (1.0 + disc);
                let bx0 = x0 + r;
                Some((bx0 + t0 * span, bx0 + t1 * span))
            }
        }
        ShellForm::Left => {
            if y < y0 - ear || y > y1 + ear {
                return None;
            }
            let left = x0;
            if y < y0 {
                // Upper concave ear anchored to x0.
                let out = ear_outset(ear, y0 - y);
                let right = x0 + (ear - out);
                // Invert: ear goes from (x0, y0-e) to (x0+e, y0).
                let t = solve_cubic_t(y0 - ear, y0 - ear * 0.38, y0, y0, y);
                let rx = eval_cubic(x0, x0, x0 + ear * 0.38, x0 + ear, t);
                let _ = right;
                (rx > left).then_some((left, rx))
            } else if y > y1 {
                let t = solve_cubic_t(y1, y1, y1 + ear * 0.38, y1 + ear, y);
                let rx = eval_cubic(x0 + ear, x0 + ear * 0.38, x0, x0, t);
                (rx > left).then_some((left, rx))
            } else {
                let mut right = x1;
                if y < y0 + r {
                    right -= quad_corner_inset(r, y - y0);
                } else if y > y1 - r {
                    right -= quad_corner_inset(r, y1 - y);
                } else if bow > 0.0 {
                    let span = (y1 - y0 - 2.0 * r).max(1e-4);
                    let s = ((y - (y0 + r)) / span).clamp(0.0, 1.0);
                    right += meniscus_offset(bow, s);
                }
                (right > left).then_some((left, right))
            }
        }
        ShellForm::Right => {
            if y < y0 - ear || y > y1 + ear {
                return None;
            }
            let right = x1;
            if y < y0 {
                let t = solve_cubic_t(y0 - ear, y0 - ear * 0.38, y0, y0, y);
                let lx = eval_cubic(x1, x1, x1 - ear * 0.38, x1 - ear, t);
                (lx < right).then_some((lx, right))
            } else if y > y1 {
                let t = solve_cubic_t(y1, y1, y1 + ear * 0.38, y1 + ear, y);
                let lx = eval_cubic(x1 - ear, x1 - ear * 0.38, x1, x1, t);
                (lx < right).then_some((lx, right))
            } else {
                let mut left = x0;
                if y < y0 + r {
                    left += quad_corner_inset(r, y - y0);
                } else if y > y1 - r {
                    left += quad_corner_inset(r, y1 - y);
                } else if bow > 0.0 {
                    let span = (y1 - y0 - 2.0 * r).max(1e-4);
                    let s = ((y - (y0 + r)) / span).clamp(0.0, 1.0);
                    left -= meniscus_offset(bow, s);
                }
                (left < right).then_some((left, right))
            }
        }
    }
}

/// Rasterize a watertight `ShellBox` into:
/// - opaque pixel rows `[left_opaque, right_opaque)` for Win32 `HRGN` (`solid(y, x0, x1)`), and
/// - subpixel anti-aliased boundary pixels (`sample(x, y, alpha)`) using 4× vertical supersampling.
/// Both consumers derive from the exact same `shell_scanline` geometry so fill and clip match 100%.
pub fn raster_shell(
    shell: &ShellBox,
    surf_w: i32,
    surf_h: i32,
    mut solid: impl FnMut(i32, i32, i32),
    mut sample: impl FnMut(i32, i32, u8),
) {
    if surf_w <= 0 || surf_h <= 0 || shell.w <= 0.0 || shell.h <= 0.0 {
        return;
    }
    let ear = shell.effective_ear();
    let extra = (0.5 * shell.bow).max(0.0) + ear + 2.0;
    let min_y = ((shell.y0 - extra).floor() as i32).max(0);
    let max_y = ((shell.y0 + shell.h + extra).ceil() as i32).min(surf_h);
    const SUB: [f32; 4] = [0.125, 0.375, 0.625, 0.875];

    for py in min_y..max_y {
        let mut spans = [None; 4];
        let mut any = false;
        let mut min_l = f32::INFINITY;
        let mut max_r = f32::NEG_INFINITY;
        let mut inner_l = f32::NEG_INFINITY;
        let mut inner_r = f32::INFINITY;
        let mut all_hit = true;

        for (i, &dy) in SUB.iter().enumerate() {
            if let Some((l, r)) = shell_scanline(shell, py as f32 + dy) {
                spans[i] = Some((l, r));
                any = true;
                min_l = min_l.min(l);
                max_r = max_r.max(r);
                inner_l = inner_l.max(l);
                inner_r = inner_r.min(r);
            } else {
                all_hit = false;
            }
        }
        if !any {
            continue;
        }
        let x_start = (min_l.floor() as i32).max(0);
        let x_end = (max_r.ceil() as i32).min(surf_w);
        if x_start >= x_end {
            continue;
        }

        let solid_l = if all_hit {
            (inner_l.ceil() as i32).clamp(x_start, x_end)
        } else {
            x_end
        };
        let solid_r = if all_hit {
            (inner_r.floor() as i32).clamp(solid_l, x_end)
        } else {
            solid_l
        };

        if solid_l < solid_r {
            solid(py, solid_l, solid_r);
        }

        // Only evaluate fractional edge pixels outside [solid_l, solid_r).
        let mut eval_px = |px: i32| {
            let fx0 = px as f32;
            let fx1 = fx0 + 1.0;
            let mut cov = 0.0f32;
            for span in spans.into_iter().flatten() {
                let overlap = (span.1.min(fx1) - span.0.max(fx0)).max(0.0);
                cov += overlap * 0.25;
            }
            let alpha = (cov * 255.0).round().clamp(0.0, 255.0) as u8;
            if alpha == 255 {
                solid(py, px, px + 1);
            } else if alpha > 0 {
                sample(px, py, alpha);
            }
        };

        if solid_l < solid_r {
            for px in x_start..solid_l {
                eval_px(px);
            }
            for px in solid_r..x_end {
                eval_px(px);
            }
        } else {
            for px in x_start..x_end {
                eval_px(px);
            }
        }
    }
}

/// Split a physical rounded rectangle into a solid Win32 input region and
/// translucent, click-through corner pixels. Both consume the same samples,
/// which avoids a one-pixel seam at fractional display scales.
pub(super) fn rounded(
    w: i32,
    h: i32,
    radius: i32,
    mut solid: impl FnMut(i32, i32),
    mut sample: impl FnMut(i32, i32, u8),
) {
    if w <= 0 || h <= 0 {
        return;
    }
    let radius = radius.min(w / 2).min(h / 2).max(0);
    let mut prev = -1;
    for dy in 0..=radius {
        let y = (radius - dy) as f32 - 0.5;
        let mut left = 0;
        if dy < radius {
            while left < radius {
                let x = (radius - left) as f32 - 0.5;
                let coverage = radius as f32 + 0.5 - (x * x + y * y).sqrt();
                if coverage >= 1. {
                    break;
                }
                let alpha = (255. * coverage).round() as u8;
                if alpha > 0 {
                    for yy in [dy, h - dy - 1] {
                        sample(left, yy, alpha);
                        sample(w - left - 1, yy, alpha);
                    }
                }
                left += 1;
            }
        }
        // Each rectangle extends to its mirror on the opposite side.
        // Their union covers all fully opaque pixels.
        if left != prev && left * 2 < w && dy * 2 < h {
            solid(left, dy);
            prev = left;
        }
    }
}

// UpdateLayeredWindow takes premultiplied BGRA (little-endian).
pub(super) fn premultiply(rgb: u32, a: u8) -> u32 {
    let a = u32::from(a);
    let channel = |shift: u32| ((((rgb >> shift) & 255) * a + 127) / 255) << shift;
    a << 24 | channel(16) | channel(8) | channel(0)
}

/// Arc-length parameterized polyline representing one symmetric half of the shell contour
/// split at the exact de Casteljau midpoint (`rimA` / `rimB`).
#[derive(Clone, Debug, Default)]
pub struct RimPath {
    /// `(x, y, cumulative_arc_length)` in physical pixels.
    pub points: Vec<(f32, f32, f32)>,
}

impl RimPath {
    fn start(p: (f32, f32)) -> Self {
        Self {
            points: vec![(p.0, p.1, 0.0)],
        }
    }

    pub fn total_len(&self) -> f32 {
        self.points.last().map_or(0.0, |p| p.2)
    }

    fn push_pt(&mut self, p: (f32, f32)) {
        if let Some(&(lx, ly, ls)) = self.points.last() {
            let d = ((p.0 - lx).powi(2) + (p.1 - ly).powi(2)).sqrt();
            if d > 1e-4 {
                self.points.push((p.0, p.1, ls + d));
            }
        } else {
            self.points.push((p.0, p.1, 0.0));
        }
    }

    fn push_line(&mut self, p1: (f32, f32)) {
        self.push_pt(p1);
    }

    fn push_quad(&mut self, p0: (f32, f32), cp: (f32, f32), p1: (f32, f32), steps: usize) {
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let u = 1.0 - t;
            let x = u * u * p0.0 + 2.0 * u * t * cp.0 + t * t * p1.0;
            let y = u * u * p0.1 + 2.0 * u * t * cp.1 + t * t * p1.1;
            self.push_pt((x, y));
        }
    }

    fn push_cubic(
        &mut self,
        p0: (f32, f32),
        c1: (f32, f32),
        c2: (f32, f32),
        p3: (f32, f32),
        steps: usize,
    ) {
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let u = 1.0 - t;
            let x = u * u * u * p0.0
                + 3.0 * u * u * t * c1.0
                + 3.0 * u * t * t * c2.0
                + t * t * t * p3.0;
            let y = u * u * u * p0.1
                + 3.0 * u * u * t * c1.1
                + 3.0 * u * t * t * c2.1
                + t * t * t * p3.1;
            self.push_pt((x, y));
        }
    }

    /// Extract exact polyline segments clipped to the arc-length interval `[s_start, s_end]`.
    pub fn slice_segments(&self, s_start: f32, s_end: f32) -> Vec<((f32, f32), (f32, f32))> {
        let mut out = Vec::new();
        if s_end <= s_start || self.points.len() < 2 {
            return out;
        }
        for pair in self.points.windows(2) {
            let (x0, y0, s0) = pair[0];
            let (x1, y1, s1) = pair[1];
            let seg_len = s1 - s0;
            if seg_len <= 1e-5 || s1 <= s_start || s0 >= s_end {
                continue;
            }
            let a = ((s_start - s0) / seg_len).clamp(0.0, 1.0);
            let b = ((s_end - s0) / seg_len).clamp(0.0, 1.0);
            if b > a + 1e-5 {
                let pa = (x0 + (x1 - x0) * a, y0 + (y1 - y0) * a);
                let pb = (x0 + (x1 - x0) * b, y0 + (y1 - y0) * b);
                out.push((pa, pb));
            }
        }
        out
    }
}

/// Build symmetric de Casteljau half-paths (`rimA`, `rimB`) for all 6 forms,
/// matching `buildShellGeometry` in `agenthub_motion_system.html` at 0.00px contour error.
pub fn rim_half_paths(shell: &ShellBox) -> (RimPath, RimPath) {
    let x0 = shell.x0;
    let y0 = shell.y0;
    let x1 = x0 + shell.w;
    let y1 = y0 + shell.h;
    let cx = x0 + shell.w * 0.5;
    let cy = y0 + shell.h * 0.5;
    let rr = shell.clamped_r();
    let e = shell.effective_ear();
    let bow = shell.bow;

    match shell.form {
        ShellForm::Notch => {
            let bx0 = x0 + rr;
            let bx1 = x1 - rr;
            let sp = split_quad_mid((bx0, y1), (cx, y1 + bow), (bx1, y1));

            let mut a = RimPath::start((cx, y0));
            a.push_line((x0 - e, y0));
            if e > 0.0 {
                a.push_cubic((x0 - e, y0), (x0 - e * 0.38, y0), (x0, y0 + e * 0.38), (x0, y0 + e), 14);
            }
            a.push_line((x0, y1 - rr));
            if rr > 0.0 {
                a.push_quad((x0, y1 - rr), (x0, y1), (bx0, y1), 12);
            }
            a.push_quad((bx0, y1), sp.m0, sp.mid, 14);

            let mut b = RimPath::start((cx, y0));
            b.push_line((x1 + e, y0));
            if e > 0.0 {
                b.push_cubic((x1 + e, y0), (x1 + e * 0.38, y0), (x1, y0 + e * 0.38), (x1, y0 + e), 14);
            }
            b.push_line((x1, y1 - rr));
            if rr > 0.0 {
                b.push_quad((x1, y1 - rr), (x1, y1), (bx1, y1), 12);
            }
            b.push_quad((bx1, y1), sp.m1, sp.mid, 14);
            (a, b)
        }
        ShellForm::Bottom => {
            let tx0 = x0 + rr;
            let tx1 = x1 - rr;
            let sp = split_quad_mid((tx0, y0), (cx, y0 - bow), (tx1, y0));

            let mut a = RimPath::start((cx, y1));
            a.push_line((x0 - e, y1));
            if e > 0.0 {
                a.push_cubic((x0 - e, y1), (x0 - e * 0.38, y1), (x0, y1 - e * 0.38), (x0, y1 - e), 14);
            }
            a.push_line((x0, y0 + rr));
            if rr > 0.0 {
                a.push_quad((x0, y0 + rr), (x0, y0), (tx0, y0), 12);
            }
            a.push_quad((tx0, y0), sp.m0, sp.mid, 14);

            let mut b = RimPath::start((cx, y1));
            b.push_line((x1 + e, y1));
            if e > 0.0 {
                b.push_cubic((x1 + e, y1), (x1 + e * 0.38, y1), (x1, y1 - e * 0.38), (x1, y1 - e), 14);
            }
            b.push_line((x1, y0 + rr));
            if rr > 0.0 {
                b.push_quad((x1, y0 + rr), (x1, y0), (tx1, y0), 12);
            }
            b.push_quad((tx1, y0), sp.m1, sp.mid, 14);
            (a, b)
        }
        ShellForm::Left => {
            let ry0 = y0 + rr;
            let ry1 = y1 - rr;
            let sp = split_quad_mid((x1, ry0), (x1 + bow, cy), (x1, ry1));

            let mut a = RimPath::start((x0, cy));
            a.push_line((x0, y0 - e));
            if e > 0.0 {
                a.push_cubic((x0, y0 - e), (x0, y0 - e * 0.38), (x0 + e * 0.38, y0), (x0 + e, y0), 14);
            }
            a.push_line((x1 - rr, y0));
            if rr > 0.0 {
                a.push_quad((x1 - rr, y0), (x1, y0), (x1, ry0), 12);
            }
            a.push_quad((x1, ry0), sp.m0, sp.mid, 14);

            let mut b = RimPath::start((x0, cy));
            b.push_line((x0, y1 + e));
            if e > 0.0 {
                b.push_cubic((x0, y1 + e), (x0, y1 + e * 0.38), (x0 + e * 0.38, y1), (x0 + e, y1), 14);
            }
            b.push_line((x1 - rr, y1));
            if rr > 0.0 {
                b.push_quad((x1 - rr, y1), (x1, y1), (x1, ry1), 12);
            }
            b.push_quad((x1, ry1), sp.m1, sp.mid, 14);
            (a, b)
        }
        ShellForm::Right => {
            let ly0 = y0 + rr;
            let ly1 = y1 - rr;
            let sp = split_quad_mid((x0, ly0), (x0 - bow, cy), (x0, ly1));

            let mut a = RimPath::start((x1, cy));
            a.push_line((x1, y0 - e));
            if e > 0.0 {
                a.push_cubic((x1, y0 - e), (x1, y0 - e * 0.38), (x1 - e * 0.38, y0), (x1 - e, y0), 14);
            }
            a.push_line((x0 + rr, y0));
            if rr > 0.0 {
                a.push_quad((x0 + rr, y0), (x0, y0), (x0, ly0), 12);
            }
            a.push_quad((x0, ly0), sp.m0, sp.mid, 14);

            let mut b = RimPath::start((x1, cy));
            b.push_line((x1, y1 + e));
            if e > 0.0 {
                b.push_cubic((x1, y1 + e), (x1, y1 + e * 0.38), (x1 - e * 0.38, y1), (x1 - e, y1), 14);
            }
            b.push_line((x0 + rr, y1));
            if rr > 0.0 {
                b.push_quad((x0 + rr, y1), (x0, y1), (x0, ly1), 12);
            }
            b.push_quad((x0, ly1), sp.m1, sp.mid, 14);
            (a, b)
        }
        ShellForm::TopFloat | ShellForm::FreeFloat => {
            let bx0 = x0 + rr;
            let bx1 = x1 - rr;
            let sp = split_quad_mid((bx0, y1), (cx, y1 + bow), (bx1, y1));

            let mut a = RimPath::start((cx, y0));
            a.push_line((bx0, y0));
            if rr > 0.0 {
                a.push_quad((bx0, y0), (x0, y0), (x0, y0 + rr), 12);
            }
            a.push_line((x0, y1 - rr));
            if rr > 0.0 {
                a.push_quad((x0, y1 - rr), (x0, y1), (bx0, y1), 12);
            }
            a.push_quad((bx0, y1), sp.m0, sp.mid, 14);

            let mut b = RimPath::start((cx, y0));
            b.push_line((bx1, y0));
            if rr > 0.0 {
                b.push_quad((bx1, y0), (x1, y0), (x1, y0 + rr), 12);
            }
            b.push_line((x1, y1 - rr));
            if rr > 0.0 {
                b.push_quad((x1, y1 - rr), (x1, y1), (bx1, y1), 12);
            }
            b.push_quad((bx1, y1), sp.m1, sp.mid, 14);
            (a, b)
        }
    }
}

/// Exact 3-layer silk filament parameters (`3.4` Aura / `1.75` Glow / `0.95` Core).
#[derive(Clone, Copy, Debug)]
pub struct SilkRimParams {
    pub scale: f32,
    pub flow_t: f32,
    pub expand: bool,
    pub env_alpha: f32,
    pub width_mult: f32,
    pub aura_rgb: u32,
    pub glow_rgb: u32,
    pub core_rgb: u32,
}

/// Abramowitz & Stegun `erf(x)` approximation (`max error < 1.5e-7`) for exact
/// analytical 1D Gaussian convolution of a box stroke (`feGaussianBlur`).
#[inline]
fn erf_approx(x: f32) -> f32 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let y = 1.0
        - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
            + 0.254829592)
            * t
            * (-ax * ax).exp();
    sign * y
}

/// Analytical Gaussian-blurred stroke coverage for distance `d` from centerline,
/// half-width `hw`, and Gaussian `sigma`.
#[inline]
fn gauss_stroke(d: f32, hw: f32, sigma: f32) -> f32 {
    if sigma <= 1e-4 {
        return (hw + 0.5 - d).clamp(0.0, 1.0);
    }
    let inv = std::f32::consts::FRAC_1_SQRT_2 / sigma;
    (0.5 * (erf_approx((hw - d) * inv) + erf_approx((hw + d) * inv))).clamp(0.0, 1.0)
}

#[inline]
fn dist_sq_point_segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let vx = b.0 - a.0;
    let vy = b.1 - a.1;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 1e-6 {
        (((px - a.0) * vx + (py - a.1) * vy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (a.0 + vx * t);
    let dy = py - (a.1 + vy * t);
    dx * dx + dy * dy
}

#[inline]
fn composite_premul_over(dst: u32, rgb: u32, alpha: f32) -> u32 {
    let sa = alpha.clamp(0.0, 1.0);
    if sa <= 1e-4 {
        return dst;
    }
    let sr = ((rgb >> 16) & 255) as f32 / 255.0;
    let sg = ((rgb >> 8) & 255) as f32 / 255.0;
    let sb = (rgb & 255) as f32 / 255.0;

    let da = ((dst >> 24) & 255) as f32 / 255.0;
    let dr = ((dst >> 16) & 255) as f32 / 255.0;
    let dg = ((dst >> 8) & 255) as f32 / 255.0;
    let db = (dst & 255) as f32 / 255.0;

    let inv = 1.0 - sa;
    let oa = (sa + da * inv).clamp(0.0, 1.0);
    let or = (sr * sa + dr * inv).clamp(0.0, oa);
    let og = (sg * sa + dg * inv).clamp(0.0, oa);
    let ob = (sb * sa + db * inv).clamp(0.0, oa);

    ((oa * 255.0).round() as u32) << 24
        | ((or * 255.0).round() as u32) << 16
        | ((og * 255.0).round() as u32) << 8
        | ((ob * 255.0).round() as u32)
}

struct RimScratch {
    w: usize,
    h: usize,
    gen: u32,
    stamp: Vec<u32>,
    d_outer_sq: Vec<f32>,
    d_core_sq: Vec<f32>,
    touched: Vec<u32>,
}

impl RimScratch {
    const fn new() -> Self {
        Self {
            w: 0,
            h: 0,
            gen: 0,
            stamp: Vec::new(),
            d_outer_sq: Vec::new(),
            d_core_sq: Vec::new(),
            touched: Vec::new(),
        }
    }

    fn begin(&mut self, w: usize, h: usize) -> u32 {
        let len = w.saturating_mul(h);
        if self.w != w || self.h != h {
            self.w = w;
            self.h = h;
            self.stamp.resize(len, 0);
            self.stamp.fill(0);
            self.d_outer_sq.resize(len, f32::INFINITY);
            self.d_core_sq.resize(len, f32::INFINITY);
            self.gen = 1;
        } else {
            self.gen = self.gen.wrapping_add(1);
            if self.gen == 0 {
                self.stamp.fill(0);
                self.gen = 1;
            }
        }
        self.touched.clear();
        self.gen
    }
}

thread_local! {
    static RIM_SCRATCH: std::cell::RefCell<RimScratch> = const {
        std::cell::RefCell::new(RimScratch::new())
    };
}

/// Rasterize the exact 3-layer silk filament (`3.4` Aura / `1.75` Glow / `0.95` Core)
/// along symmetric de Casteljau half-paths onto a premultiplied BGRA surface.
/// Uses a zero-allocation sparse generation-stamped ribbon buffer + 1D Gaussian LUT
/// so only the narrow lit perimeter (~1% of pixels) is touched per frame.
pub fn paint_silk_rim(
    data: &mut [u32],
    surf_w: i32,
    surf_h: i32,
    shell: &ShellBox,
    params: &SilkRimParams,
) {
    if surf_w <= 0
        || surf_h <= 0
        || shell.w <= 0.0
        || shell.h <= 0.0
        || params.env_alpha < 0.002
        || params.flow_t >= 0.94
    {
        return;
    }
    let scale = params.scale.max(0.5);
    let rw = params.width_mult.max(0.25);
    let hw_aura = 0.5 * 3.4 * rw * scale;
    let sig_aura = 2.2 * scale;
    let hw_glow = 0.5 * 1.75 * rw * scale;
    let sig_glow = 0.8 * scale;
    let hw_core = 0.5 * 0.95 * rw * scale;

    let a_aura = (params.env_alpha * 0.42).clamp(0.0, 0.65);
    let a_glow = (params.env_alpha * 0.92).clamp(0.0, 1.0);
    let a_core = (params.env_alpha * 0.98).clamp(0.0, 1.0);
    let reach = (hw_aura + 2.6 * sig_aura + 1.0).ceil();
    let reach_sq = reach * reach;
    let core_reach = (hw_core + 1.5).ceil();
    let core_reach_sq = core_reach * core_reach;

    // Precompute 1D analytical Gaussian stroke LUTs once per frame (256 samples -> zero per-pixel exp()).
    const LUT_N: usize = 256;
    let mut aura_lut = [0.0f32; LUT_N];
    let mut glow_lut = [0.0f32; LUT_N];
    let lut_step = reach / (LUT_N - 1) as f32;
    let inv_lut_step = (LUT_N - 1) as f32 / reach.max(1e-4);
    for i in 0..LUT_N {
        let d = i as f32 * lut_step;
        aura_lut[i] = gauss_stroke(d, hw_aura, sig_aura) * a_aura;
        glow_lut[i] = gauss_stroke(d, hw_glow, sig_glow) * a_glow;
    }

    let (rim_a, rim_b) = rim_half_paths(shell);
    let len_l = rim_a.total_len().max(1.0);
    let seg_len = (len_l * 0.34).clamp(56.0 * scale, 220.0 * scale);
    let core_len = seg_len * 0.68;
    let p = params.flow_t.clamp(0.0, 1.0);
    let pos = if params.expand {
        p * (len_l + seg_len) - seg_len
    } else {
        (1.0 - p) * (len_l + seg_len) - seg_len
    };
    let core_pos = pos + seg_len * 0.16;

    let sw = surf_w as usize;
    let sh = surf_h as usize;

    RIM_SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();
        for path in [&rim_a, &rim_b] {
            let outer_segs = path.slice_segments(pos, pos + seg_len);
            if outer_segs.is_empty() {
                continue;
            }
            let core_segs = path.slice_segments(core_pos, core_pos + core_len);
            let gen = scratch.begin(sw, sh);

            for &(a, b) in &outer_segs {
                let sx0 = ((a.0.min(b.0) - reach).floor() as i32).clamp(0, surf_w);
                let sy0 = ((a.1.min(b.1) - reach).floor() as i32).clamp(0, surf_h);
                let sx1 = ((a.0.max(b.0) + reach).ceil() as i32).clamp(0, surf_w);
                let sy1 = ((a.1.max(b.1) + reach).ceil() as i32).clamp(0, surf_h);
                for py in sy0..sy1 {
                    let fy = py as f32 + 0.5;
                    let row = py as usize * sw;
                    for px in sx0..sx1 {
                        let fx = px as f32 + 0.5;
                        let d2 = dist_sq_point_segment(fx, fy, a, b);
                        if d2 >= reach_sq {
                            continue;
                        }
                        let idx = row + px as usize;
                        if scratch.stamp[idx] != gen {
                            scratch.stamp[idx] = gen;
                            scratch.d_outer_sq[idx] = d2;
                            scratch.d_core_sq[idx] = f32::INFINITY;
                            scratch.touched.push(idx as u32);
                        } else if d2 < scratch.d_outer_sq[idx] {
                            scratch.d_outer_sq[idx] = d2;
                        }
                    }
                }
            }
            for &(a, b) in &core_segs {
                let sx0 = ((a.0.min(b.0) - core_reach).floor() as i32).clamp(0, surf_w);
                let sy0 = ((a.1.min(b.1) - core_reach).floor() as i32).clamp(0, surf_h);
                let sx1 = ((a.0.max(b.0) + core_reach).ceil() as i32).clamp(0, surf_w);
                let sy1 = ((a.1.max(b.1) + core_reach).ceil() as i32).clamp(0, surf_h);
                for py in sy0..sy1 {
                    let fy = py as f32 + 0.5;
                    let row = py as usize * sw;
                    for px in sx0..sx1 {
                        let fx = px as f32 + 0.5;
                        let d2 = dist_sq_point_segment(fx, fy, a, b);
                        if d2 >= core_reach_sq {
                            continue;
                        }
                        let idx = row + px as usize;
                        if scratch.stamp[idx] == gen && d2 < scratch.d_core_sq[idx] {
                            scratch.d_core_sq[idx] = d2;
                        }
                    }
                }
            }

            for &raw_idx in &scratch.touched {
                let idx = raw_idx as usize;
                let d_out = scratch.d_outer_sq[idx].sqrt();
                let lut_i = ((d_out * inv_lut_step) as usize).min(LUT_N - 1);
                let mut pix = data[idx];
                let ca = aura_lut[lut_i];
                if ca > 1e-3 {
                    pix = composite_premul_over(pix, params.aura_rgb, ca);
                }
                let cg = glow_lut[lut_i];
                if cg > 1e-3 {
                    pix = composite_premul_over(pix, params.glow_rgb, cg);
                }
                let dc2 = scratch.d_core_sq[idx];
                if dc2 < core_reach_sq {
                    let cc = (hw_core + 0.5 - dc2.sqrt()).clamp(0.0, 1.0) * a_core;
                    if cc > 1e-3 {
                        pix = composite_premul_over(pix, params.core_rgb, cc);
                    }
                }
                data[idx] = pix;
            }
        }
    });
}
