//! Time just the shared raster, including a fresh RGBA buffer for each frame.
//! This deliberately excludes window compositing, IPC and platform timers.
use agenthub::pet::{render, FRAME_COUNT, POSE_COUNT};
use std::{hint::black_box, time::Instant};

fn main() {
    const CYCLE: usize = POSE_COUNT as usize * FRAME_COUNT as usize;
    let draw = |i: usize| {
        let pose = (i % POSE_COUNT as usize) as u8;
        let frame = (i % CYCLE / POSE_COUNT as usize) as u8;
        black_box(render(pose, frame))
    };
    for i in 0..10 * CYCLE {
        draw(i);
    }
    const N: usize = 100 * CYCLE;
    for i in 1..=3 {
        let start = Instant::now();
        for j in 0..N {
            draw(j);
        }
        println!(
            "run {i} / {N} frames / {:.2} us per frame",
            start.elapsed().as_secs_f64() * 1e6 / N as f64
        );
    }
}
