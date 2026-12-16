//! Time just the shared raster, including a fresh RGBA buffer for each frame.
//! This deliberately excludes window compositing, IPC and platform timers.
use std::{hint::black_box, time::Instant};

fn main() {
    let draw = |i: usize| black_box(agenthub::pet::render((i % 7) as u8, (i % 13) as u8));
    for i in 0..910 {
        draw(i);
    }
    const N: usize = 9100;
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
