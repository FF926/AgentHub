//! Split a physical rounded rectangle into a solid Win32 input region and
//! translucent, click-through corner pixels. Both consume the same samples,
//! which avoids a one-pixel seam at fractional display scales.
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
