//! One codec for the two native clients. Limit the input and dimensions before
//! allocating decoded frames. Windows does not need a system WebP extension.
use image::{
    codecs::png::PngEncoder, imageops::FilterType, ExtendedColorType, ImageEncoder, ImageFormat,
    ImageReader, RgbaImage,
};
use std::{borrow::Cow, io::Cursor};

const STANDARD: (u32, u32) = (1536, 1872);
const INVALID: &str = "请选择有效的 8×9 PNG 或 WebP 透明图集（最大 16 MiB）。";

fn load(bytes: &[u8]) -> Option<(RgbaImage, &'static str)> {
    if bytes.len() > super::MAX_BYTES {
        return None;
    }
    let format = image::guess_format(bytes).ok()?;
    let ext = match format {
        ImageFormat::Png => "png",
        ImageFormat::WebP => "webp",
        _ => return None,
    };
    let (w, h) = ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .ok()?;
    if !(128..=3072).contains(&w) || !(144..=3744).contains(&h) || w % 8 != 0 || h % 9 != 0 {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(3072);
    limits.max_image_height = Some(3744);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgba8();
    if image.dimensions() != (w, h) || !image.pixels().any(|p| p[3] > 16) {
        return None;
    }
    Some((image, ext))
}

pub fn decode_sheet(bytes: &[u8]) -> Option<Vec<u8>> {
    let (image, _) = load(bytes)?;
    Some(image::imageops::resize(&image, 768, 864, FilterType::Nearest).into_raw())
}

fn png(image: &RgbaImage) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgba8,
        )
        .ok()?;
    (bytes.len() <= super::MAX_BYTES).then_some(bytes)
}

/// Preserve the exact source file unless the receiving app needs a different canvas.
pub(super) fn prepare(
    bytes: &[u8],
    codex: bool,
) -> Result<(Cow<'_, [u8]>, &'static str), &'static str> {
    let (sheet, ext) = load(bytes).ok_or(INVALID)?;
    if codex && sheet.dimensions() != STANDARD {
        let (w, h) = STANDARD;
        let out = image::imageops::resize(&sheet, w, h, FilterType::Nearest);
        return Ok((Cow::Owned(png(&out).ok_or(INVALID)?), "png"));
    }
    Ok((Cow::Borrowed(bytes), ext))
}

/// Export the currently configured native character. Use a 192×208 cell with
/// eight transparent pixels above and below the doubled 96×96 artwork.
pub fn builtin_sheet() -> Vec<u8> {
    const POSES: [u8; 9] = [0, 1, 2, 5, 5, 7, 4, 3, 6];
    const FRAMES: [u32; 9] = [6, 8, 8, 4, 5, 8, 6, 6, 6];
    let mut sheet = RgbaImage::new(STANDARD.0, STANDARD.1);
    for (row, pose) in POSES.into_iter().enumerate() {
        for col in 0..FRAMES[row] {
            let frame = 1 + (col as u8 * if row == 4 { 2 } else { 1 }) % 12;
            let bytes = crate::pet::render(pose, frame);
            let tile = RgbaImage::from_raw(96, 96, bytes).expect("native RGBA dimensions");
            let tile = image::imageops::resize(&tile, 192, 192, FilterType::Nearest);
            image::imageops::replace(&mut sheet, &tile, col as i64 * 192, row as i64 * 208 + 8);
        }
    }
    png(&sheet).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_export_is_a_standard_atlas_with_clear_unused_cells() {
        let bytes = builtin_sheet();
        let (sheet, ext) = load(&bytes).unwrap();
        assert_eq!((sheet.dimensions(), ext), (STANDARD, "png"));
        for (row, count) in [6, 8, 8, 4, 5, 8, 6, 6, 6].into_iter().enumerate() {
            for col in 0..8 {
                let area = image::imageops::crop_imm(&sheet, col * 192, row as u32 * 208, 192, 208);
                assert_eq!(area.to_image().pixels().any(|p| p[3] > 16), col < count);
            }
        }
        assert_eq!(decode_sheet(&bytes).unwrap().len(), 768 * 864 * 4);
    }

    #[test]
    fn webp_import_preserves_bytes_and_all_nine_rows() {
        let mut atlas = RgbaImage::new(128, 144);
        for (x, y, pixel) in atlas.enumerate_pixels_mut() {
            *pixel = image::Rgba([(x / 16) as u8, (y / 16) as u8, 5, 255]);
        }
        let mut bytes = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut bytes)
            .write_image(atlas.as_raw(), 128, 144, ExtendedColorType::Rgba8)
            .unwrap();
        let (original, ext) = prepare(&bytes, false).unwrap();
        assert_eq!(ext, "webp");
        assert_eq!(original.as_ref(), bytes.as_slice());
        let pixels = decode_sheet(&bytes).unwrap();
        for row in 0..9 {
            for col in 0..8 {
                let at = ((row * 96 + 48) * 768 + col * 96 + 48) * 4;
                assert_eq!(&pixels[at..at + 4], &[col as u8, row as u8, 5, 255]);
            }
        }
    }

    #[test]
    fn resize_for_codex_only_and_reject_corrupt_or_blank_images() {
        let mut img = RgbaImage::new(128, 144);
        assert!(load(&png(&img).unwrap()).is_none());
        img.put_pixel(8, 8, image::Rgba([1, 2, 3, 255]));
        let raw = png(&img).unwrap();
        assert!(load(&raw[..30]).is_none());
        assert!(matches!(prepare(&raw, false).unwrap().0, Cow::Borrowed(_)));
        let (normalized, _) = prepare(&raw, true).unwrap();
        assert_eq!(load(&normalized).unwrap().0.dimensions(), STANDARD);
        assert!(load(&png(&RgbaImage::new(129, 145)).unwrap()).is_none());
    }
}
