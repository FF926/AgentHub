// Both cover types are decorative local artwork. Only bounded, cropped pixels
// survive import. Session data, source paths and metadata never enter the cache.
use super::{blend, themed, Surface, BASE, RECT};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

const LAKE: &[u8] = include_bytes!("../../../assets/Lake.jpg");
const LIMIT: u64 = 20 * 1024 * 1024;
const INVALID: &str = "无法读取图片，请选择 20 MB 以内的 JPG 或 PNG。";
const STORAGE: &str = "无法更新本地主题图片。";

#[derive(Clone, Copy)]
struct Format {
    slot: usize,
    width: usize,
    height: usize,
    name: &'static str,
}

const COVER: Format = Format { slot: 0, width: 1000, height: 400, name: "lake-cover-v1" };
const GLASS: Format = Format { slot: 1, width: 320, height: 128, name: "obsidian-frost-v1" };

fn format(index: usize) -> Option<Format> {
    match index {
        0 => Some(COVER),
        3 => Some(GLASS),
        _ => None,
    }
}

#[cfg(all(target_env = "msvc", target_arch = "x86_64"))]
fn decode(bytes: &[u8], f: Format) -> Option<Vec<u32>> {
    extern "C" {
        fn agenthub_decode_cover(data: *const u8, bytes: u32, width: u32, height: u32,
            pixels: *mut u8, capacity: u32) -> bool;
    }
    if bytes.len() as u64 > LIMIT { return None; }
    let mut data = vec![0u32; f.width * f.height];
    // SAFETY: WIC reads the slice synchronously and receives the exact byte
    // length of the output. Neither buffer may be retained by the decoder.
    let ok = unsafe {
        agenthub_decode_cover(bytes.as_ptr(), bytes.len() as u32, f.width as u32, f.height as u32,
            data.as_mut_ptr().cast(), (data.len() * 4) as u32)
    };
    ok.then_some(data)
}

#[cfg(not(all(target_env = "msvc", target_arch = "x86_64")))]
fn decode(_: &[u8], _: Format) -> Option<Vec<u32>> { None }

// Only the cropped 320 × 128 photo is filtered. Reuse it across paints
// until the slider changes radius or the user replaces the picture.
fn frost(data: &mut [u32], radius: usize) {
    if radius == 0 { return; }
    fn pass(src: &[u32], dst: &mut [u32], len: usize, stride: usize, lines: usize, step: usize, radius: usize) {
        for line in 0..lines {
            let base = line * step;
            let pixel = |i: usize| src[base + i.min(len - 1) * stride];
            let mut sum = [0u32; 3];
            for i in 0..=2 * radius {
                let p = pixel(i.saturating_sub(radius));
                for (channel, v) in sum.iter_mut().enumerate() {
                    *v += (p >> (channel * 8)) & 255;
                }
            }
            for i in 0..len {
                let mut color = 0;
                let add = pixel(i + radius + 1);
                let sub = pixel(i.saturating_sub(radius));
                for (channel, v) in sum.iter_mut().enumerate() {
                    let shift = channel * 8;
                    color |= ((*v + radius as u32) / (2 * radius + 1) as u32) << shift;
                    *v += (add >> shift) & 255;
                    *v -= (sub >> shift) & 255;
                }
                dst[base + i * stride] = color;
            }
        }
    }
    let (w, h) = (GLASS.width, GLASS.height);
    let mut scratch = vec![0; w * h];
    for _ in 0..3 {
        pass(data, &mut scratch, w, 1, h, w, radius);
        pass(&scratch, data, h, w, w, 1, radius);
    }
}

fn read_limited(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > limit { return None; }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn load(root: &Path, f: Format) -> Option<Vec<u32>> {
    let len = f.width * f.height * 4;
    let bytes = read_limited(&root.join(f.name), (len + 32) as u64)?;
    if bytes.len() != len + 32 { return None; }
    let (raw, checksum) = bytes.split_at(len);
    if &Sha256::digest(raw)[..] != checksum { return None; }
    Some(raw.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])).collect())
}

fn save(path: &Path, pixels: &[u32]) -> std::io::Result<()> {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default().as_nanos();
    let tmp = path.with_extension(format!("{}.{nonce}.tmp", std::process::id()));
    let raw: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
    let mut out = fs::File::create_new(&tmp)?;
    let result = (|| {
        out.write_all(&raw)?;
        out.write_all(&Sha256::digest(&raw))?;
        out.sync_all()?;
        drop(out);
        fs::rename(&tmp, path)
    })();
    if result.is_err() { let _ = fs::remove_file(tmp); }
    result
}

#[derive(Default)]
struct Store {
    root: Option<PathBuf>,
    images: [Option<Vec<u32>>; 2],
    frosted: Option<(usize, Vec<u32>)>,
}

impl Store {
    fn open(root: Option<PathBuf>) -> Self {
        let images = [COVER, GLASS].map(|f| root.as_deref().and_then(|p| load(p, f)));
        Self { root, images, frosted: None }
    }
    fn photo(&mut self, strength: u8) -> Option<&[u32]> {
        let pixels = self.images[GLASS.slot].as_ref()?;
        let radius = (strength.min(100) as usize + 2) / 5;
        if self.frosted.as_ref().map(|v| v.0) != Some(radius) {
            let mut data = pixels.clone();
            frost(&mut data, radius);
            self.frosted = Some((radius, data));
        }
        self.frosted.as_ref().map(|v| v.1.as_slice())
    }
    fn update(&mut self, f: Format, pixels: Option<Vec<u32>>) -> Result<(), &'static str> {
        let root = self.root.as_ref().ok_or(STORAGE)?;
        let file = root.join(f.name);
        if let Some(data) = pixels.as_deref() {
            fs::create_dir_all(root).and_then(|_| save(&file, data)).map_err(|_| STORAGE)?;
        } else if let Err(e) = fs::remove_file(file) {
            if e.kind() != std::io::ErrorKind::NotFound { return Err(STORAGE); }
        }
        self.images[f.slot] = pixels;
        if f.slot == GLASS.slot { self.frosted = None; }
        Ok(())
    }
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::new(Store::default());
}

pub(crate) fn init(smoke: bool) {
    let root = if smoke { None } else {
        std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("AgentHub"))
    };
    STORE.with(|s| s.replace(Store::open(root)));
}

pub(crate) fn custom(index: usize) -> bool {
    format(index).is_some_and(|f| STORE.with(|s| s.borrow().images[f.slot].is_some()))
}

pub(crate) fn replace(index: usize, path: &Path) -> Result<(), &'static str> {
    let f = format(index).ok_or(INVALID)?;
    let bytes = read_limited(path, LIMIT).ok_or(INVALID)?;
    let data = decode(&bytes, f).ok_or(INVALID)?;
    STORE.with(|s| s.borrow_mut().update(f, Some(data)))
}

pub(crate) fn reset(index: usize) -> Result<(), &'static str> {
    let f = format(index).ok_or(INVALID)?;
    STORE.with(|s| s.borrow_mut().update(f, None))
}

pub(super) fn paint(surf: &mut Surface<'_>, r: RECT, _dpi: i32) {
    static PHOTO: OnceLock<Option<Vec<u32>>> = OnceLock::new();
    if custom(0) {
        STORE.with(|s| {
            if let Some(data) = &s.borrow().images[COVER.slot] {
                draw(surf, r, Some(data), COVER, r.bottom);
            }
        });
    } else if let Some(data) = PHOTO.get_or_init(|| decode(LAKE, COVER)) {
        draw(surf, r, Some(data), COVER, r.bottom);
    }
}

pub(super) fn glass(surf: &mut Surface<'_>, r: RECT, end: i32) {
    let strength = crate::windows::preferences::glass_strength();
    STORE.with(|s| {
        draw(surf, r, s.borrow_mut().photo(strength), GLASS, end);
    });
}

fn draw(surf: &mut Surface<'_>, r: RECT, data: Option<&[u32]>, f: Format, end: i32) {
    let w = (r.right - r.left).max(1);
    let h = (r.bottom - r.top).max(1);
    let scale = (f.width as f32 / w as f32).min(f.height as f32 / h as f32);
    let crop_x = (f.width as f32 - w as f32 * scale) / 2.;
    let crop_y = (f.height as f32 - h as f32 * scale) / 2.;
    let base = themed(BASE);
    let navy = f.slot == GLASS.slot && super::CUSTOM.get()[0].is_none();
    let smooth = |x: f32| { let t = x.clamp(0., 1.); t * t * (3. - 2. * t) };
    for y in r.top.max(0)..r.bottom.min(surf.h).min(end) {
        let v = (y - r.top) as f32 / (h - 1).max(1) as f32;
        let fade = if end < r.bottom {
            1. - smooth((y - r.top) as f32 / (end - r.top - 1).max(1) as f32)
        } else { 1. };
        let tint = if navy {
            let top = blend(0x132031, base, smooth(v / 0.48));
            blend(base, blend(top, 0x0a0b0e, smooth((v - 0.48) / 0.52)), fade)
        } else { base };
        let sy = ((y - r.top) as f32 * scale + crop_y) as usize;
        // A white picture must not wash out the title, buttons or glyphs.
        let opacity = if f.slot == GLASS.slot {
            0.22 * fade * (1. - 0.48 * smooth(v))
        } else {
            (0.34 + 0.58 * smooth((v - 0.28) / 0.12)) * (1. - smooth((v - 0.40) / 0.57))
        };
        for x in r.left.max(0)..r.right.min(surf.w) {
            let dst = &mut surf.data[(y * surf.w + x) as usize];
            if *dst != base { continue; }
            *dst = if let Some(pixels) = data {
                let sx = ((x - r.left) as f32 * scale + crop_x) as usize;
                let photo = pixels[sy.min(f.height - 1) * f.width + sx.min(f.width - 1)] & 0xffffff;
                blend(tint, photo, opacity)
            } else { tint };
        }
    }
}

#[test]
fn changing_strength_does_not_accumulate_blur() {
    let mut store = Store::default();
    let mut pixels = vec![0u32; GLASS.width * GLASS.height];
    pixels[..GLASS.width * GLASS.height / 2].fill(0xffffff);
    store.images[GLASS.slot] = Some(pixels.clone());
    let soft = store.photo(25).unwrap().to_vec();
    assert_ne!(soft, pixels);
    assert_ne!(store.photo(100).unwrap(), soft);
    assert_eq!(store.photo(25).unwrap(), soft);
    assert_eq!(store.photo(0).unwrap(), pixels);
}

// Run in the native smoke test after COM initialization. Never touch the
// user's cache, including when this is invoked from a populated profile.
pub(crate) fn smoke() -> bool {
    let root = std::env::temp_dir().join(format!("AgentHub-cover-{}", std::process::id()));
    if fs::create_dir(&root).is_err() { return false; }
    let saved = STORE.with(|s| s.replace(Store::open(Some(root.clone()))));
    let result = (|| -> Result<bool, &'static str> {
        let input = root.join("input.jpg");
        fs::write(&input, LAKE).map_err(|_| STORAGE)?;
        replace(0, &input)?;
        replace(3, &input)?;
        // Replacing an existing file exercises atomic overwrite. A square
        // PNG also drives the crop, scale and premultiplied alpha path.
        let png = root.join("图标.png");
        fs::write(&png, include_bytes!("../../../assets/icons/codex.png")).map_err(|_| STORAGE)?;
        replace(3, &png)?;
        fs::write(&input, b"invalid image").map_err(|_| STORAGE)?;
        let rejected = replace(0, &input).is_err() && custom(0) && custom(3);
        STORE.with(|s| s.replace(Store::open(Some(root.clone()))));
        let restored = custom(0) && custom(3);
        reset(0)?;
        let independent = !custom(0) && custom(3);
        fs::write(root.join(GLASS.name), b"truncated").map_err(|_| STORAGE)?;
        STORE.with(|s| s.replace(Store::open(Some(root.clone()))));
        let fallback = !custom(3);
        reset(3)?;
        Ok(rejected && restored && independent && fallback && !custom(3))
    })();
    STORE.with(|s| s.replace(saved));
    let clean = fs::remove_dir_all(&root).is_ok();
    clean && result == Ok(true)
}
