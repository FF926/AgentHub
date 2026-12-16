//! Render all poses in a single PPM image, optionally using a local theme.
//! cargo run --example otter-sheet -- preview.ppm [examples/otter-mint.json]
use agenthub::pet::{render, POSE_COUNT, SIDE};
use serde_json::json;
use std::{error::Error, fs::File, io::Write};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let out = args.next().ok_or("请提供新文件路径，如 preview.ppm")?;
    if let Some(theme) = args.next() {
        if args.next().is_some() {
            return Err("只接受输出文件和一份可选的 JSON 主题".into());
        }
        // Reuse the native importer in demo mode so neither preview nor
        // validation attempts can change the desktop's saved preferences.
        let demo = agenthub::request(json!({"op":"demo", "enabled":true}));
        if demo["ok"] != true {
            return Err("无法进入演示模式".into());
        }
        let path = std::path::absolute(theme)?;
        let reply = agenthub::request(json!({
            "op":"petSettings", "importPath":path.to_str().ok_or("请选择 Unicode 路径")?
        }));
        if reply["ok"] != true {
            return Err(reply["error"].as_str().unwrap_or("主题加载失败").into());
        }
    }

    const PAD: usize = 8;
    const TILE: usize = SIDE + 2 * PAD;
    const WIDTH: usize = TILE * POSE_COUNT as usize;
    const FRAMES: [u8; 4] = [0, 2, 6, 10];
    let mut image = File::create_new(out)?;
    write!(image, "P6\n{WIDTH} {}\n255\n", TILE * FRAMES.len())?;
    for frame in FRAMES {
        let bg = if frame == 0 { [255; 3] } else { [17, 19, 24] };
        let mut row = vec![bg; TILE * WIDTH];
        for pose in 0..POSE_COUNT {
            let x = pose as usize * TILE + PAD;
            for (i, px) in render(pose, frame).as_chunks::<4>().0.iter().enumerate() {
                if px[3] == 255 {
                    row[(i / SIDE + PAD) * WIDTH + x + i % SIDE].copy_from_slice(&px[..3]);
                }
            }
        }
        image.write_all(row.as_flattened())?;
    }
    Ok(())
}
