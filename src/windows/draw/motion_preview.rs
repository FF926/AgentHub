//! Optional fixed-clock export for --ui-smoke. The native compositor only
//! reads the two fixture DIBs. No display capture or external process here.
use super::*;
use attention::{AgentState, FlowMode, RimFlowEngine, StardustField, StateDebouncer};
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant};

const FPS: usize = 60;
const DPI: i32 = 192;

// Set AGENTHUB_MOTION_PREVIEW to an existing scratch directory. Output is
// top-down rawvideo, e.g. ffmpeg -f rawvideo -pixel_format bgr0 -video_size
// <WxH> -framerate 60 -i <file> -pix_fmt yuv420p -movflags +faststart out.mp4
pub(in crate::windows) unsafe fn export(app: &mut App, dir: &Path) -> io::Result<()> {
    let dock = app.dock;
    app.dock = Dock::Top;
    let first = app.snapshot["sessions"][0].clone();
    let scenes = [AgentState::Running, AgentState::Pending].map(|expected| {
        if expected == AgentState::Pending {
            let task = &mut app.snapshot["sessions"][0];
            task["status"] = json!("approval");
            task["title"] = json!("重新连接音频设备");
            task["summary"] = json!("需要允许访问蓝牙设备列表。");
        }
        app.sync_slots();
        let state = attention::snapshot_agent_state(&app.snapshot, &app.alerts, None);
        (app.layout(DPI), state, expected)
    });
    app.snapshot["sessions"][0] = first;
    app.dock = dock;
    app.sync_slots();
    if scenes
        .iter()
        .any(|(frame, state, expected)| !frame.notch || state != expected)
    {
        return Err(io::Error::other("unexpected motion preview fixture"));
    }

    let pad = px(DPI, 14);
    let width = px(DPI, scenes[0].0.width) + 2 * pad;
    let canvas_height = scenes[0].0.height.max(scenes[1].0.height);
    let height = px(DPI, canvas_height) + pad;
    let path = dir.join(format!("frames-{width}x{height}-{FPS}.bgr0"));
    let mut output = std::fs::File::create_new(&path)?;
    let mut slots = StateDebouncer::default();
    let mut dust = StardustField::default();
    let mut flow = RimFlowEngine::new();
    let start = Instant::now();
    for (clip, (mut frame, state, _)) in scenes.into_iter().enumerate() {
        frame.height = canvas_height;
        let base = start + Duration::from_secs(3 * clip as u64);
        let area = frame
            .panel
            .ok_or_else(|| io::Error::other("missing panel"))?;
        let mut panel = kinetics::Panel::new();
        panel.layout(base, area.3, false, false);
        panel.target(base, false, false);
        flow.set_state(state, false, base);
        let active: Vec<_> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                Op::SlotRing(_, name, opt) if !name.is_empty() => {
                    Some((*name, slots.observe(name, opt.state, base)))
                }
                _ => None,
            })
            .collect();
        frame.cache_transition(true);
        let source = frame
            .transition
            .as_ref()
            .ok_or_else(|| io::Error::other("missing DIB"))?
            .dc;
        for i in 0..3 * FPS {
            let now = base + Duration::from_secs_f64(i as f64 / FPS as f64);
            let open = (FPS / 4..FPS * 2).contains(&i);
            if panel.open != open {
                panel.target(now, open, true);
                flow.trigger(
                    if open {
                        FlowMode::Expand
                    } else {
                        FlowMode::Collapse
                    },
                    now,
                );
            }
            dust.step(&active, now);
            frame.tick_slots(&slots, &dust, now);
            let amount = panel.position(now);
            frame.set_rim(flow.step(now), flow.current_glow_rgb());
            frame.present_liquid(
                panel.height_f32(),
                panel.veil(),
                panel.cross_amount(),
                panel.meniscus_bow(),
                panel.ear_radius(),
                panel.motion_factor(),
            );
            let mut mat = Mask::new(&frame, amount)
                .on_white(source)
                .ok_or_else(|| io::Error::other("compositing failed"))?;
            // Remove the test canvas top padding so the notch touches the edge.
            if mat.width != width || mat.height - pad != height {
                return Err(io::Error::other("unexpected fixture bounds"));
            }
            let data = &mat.surface().data[(pad * width) as usize..];
            // A top-down 32-bit DIB stores contiguous, initialized BGR0 pixels.
            let bytes =
                std::slice::from_raw_parts(data.as_ptr().cast(), std::mem::size_of_val(data));
            output.write_all(bytes)?;
        }
    }
    eprintln!("AgentHub motion preview: {}", path.display());
    Ok(())
}
