// Decorative artwork, never a preview of session data. Decode the bundled
// image lazily once, then use the same read-only pixels on each repaint.
use super::*;
const W: usize = 1000;
const H: usize = 400;

#[cfg(all(target_env="msvc", target_arch="x86_64"))]
fn load() -> Option<Vec<u32>> {
    extern "C" {
        fn agenthub_decode_cover(jpeg: *const u8, bytes: u32, width: u32, height: u32,
            pixels: *mut u8, capacity: u32) -> bool;
    }
    let jpeg = include_bytes!("../../../assets/Lake.jpg");
    let mut data = vec![0u32; W * H];
    // SAFETY: WIC consumes this static JPEG synchronously and can only
    // write into the supplied, dimension-checked BGRX buffer.
    let ok = unsafe {
        agenthub_decode_cover(jpeg.as_ptr(), jpeg.len() as u32, W as u32, H as u32,
            data.as_mut_ptr().cast(), (data.len()*4) as u32)
    };
    ok.then_some(data)
}

#[cfg(not(all(target_env="msvc", target_arch="x86_64")))]
fn load() -> Option<Vec<u32>> { None }

pub(super) fn paint(surf: &mut Surface<'_>, r: RECT, _dpi: i32) {
    static PHOTO: std::sync::OnceLock<Option<Vec<u32>>> = std::sync::OnceLock::new();
    let Some(data) = PHOTO.get_or_init(load) else {return};
    let w = (r.right-r.left).max(1);
    let h = (r.bottom-r.top).max(1);
    let scale = (W as f32 / w as f32).min(H as f32 / h as f32);
    let crop_x = (W as f32 - w as f32 * scale) / 2.;
    let crop_y = (H as f32 - h as f32 * scale) / 2.;
    let base = themed(BASE);
    for y in r.top.max(0)..r.bottom.min(surf.h) {
        let v = (y-r.top) as f32 / h as f32;
        let sy = ((y-r.top) as f32 * scale + crop_y) as usize;
        // Top scrim under glyphs, transparent centre, soft fade into text.
        let t = ((v - 0.36)/0.63).clamp(0.,1.);
        let a = ((v-0.24)/0.15).clamp(0.,1.);
        let opacity = (0.40 + 0.58*a*a*(3.-2.*a)) * (1.-t*t*(3.-2.*t));
        for x in r.left.max(0)..r.right.min(surf.w) {
            let dst = &mut surf.data[(y*surf.w+x) as usize];
            if *dst != base {continue}
            let sx = ((x-r.left) as f32 * scale + crop_x) as usize;
            let photo = data[sy.min(H-1)*W+sx.min(W-1)] & 0xffffff;
            *dst = blend(base, photo, opacity);
        }
    }
}
