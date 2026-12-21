//! Pixel art on a 48×48 logical grid, doubled into the native bitmap.
//! Order is significant: tail → torso → ears & head → hands → computer → signal.
use super::skin::Skin;

const INK: u32 = 0x281E31;
const PAPER: u32 = 0xFFFDF4;
const ROSE: u32 = 0xFF9879;
// Keep task signals legible on every skin, including custom palettes.
const QUESTION: u32 = 0x7BC3FF;
const COMPLETE: u32 = 0x52E5AD;
const APPROVAL: u32 = 0xFFC056;

fn shade(x: u32, y: u32, k: u32) -> u32 {
    let mix = |n: u32| ((((x >> n) & 255) * (8 - k) + ((y >> n) & 255) * k) / 8) << n;
    mix(16) | mix(8) | mix(0)
}

struct Sprite<'a>(&'a mut [u8]);
impl Sprite<'_> {
    fn bar(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let [_, r, g, b] = c.to_be_bytes();
        for j in y.max(0)..(y + h).min(48) {
            for i in x.max(0)..(x + w).min(48) {
                let p = 4 * (192 * j + 2 * i) as usize;
                let pair = [r, g, b, 255, r, g, b, 255];
                self.0[p..p + 8].copy_from_slice(&pair);
                self.0[p + 384..p + 392].copy_from_slice(&pair);
            }
        }
    }
    fn oval(&mut self, x: i32, y: i32, rx: i32, ry: i32, c: u32) {
        for i in -ry..=ry {
            let mut n = rx;
            while n > 0
                && (2 * n) * (2 * n) * (2 * ry + 1).pow(2) + (2 * i) * (2 * i) * (2 * rx + 1).pow(2)
                    > ((2 * rx + 1) * (2 * ry + 1)).pow(2)
            {
                n -= 1;
            }
            self.bar(x - n, y + i, n * 2 + 1, 1, c);
        }
    }
    fn bun(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        self.oval(x, y, w, h, INK);
        self.oval(x, y, w - 1, h - 1, c);
    }
    // Distinct silhouettes, shared paws, keyboard and task signals.
    fn companion(&mut self, kind: u8, y: i32, phase: i32, blink: bool, look: i32, s: Skin) {
        let x = 22;
        self.bun(x, 36, 12, 10, s.fur);
        self.bun(15, 43, 5, 3, s.cream);
        self.bun(29, 43, 5, 3, s.cream);
        self.companion_head(kind, y, phase, blink, look, s);
    }

    fn companion_head(&mut self, kind: u8, y: i32, phase: i32, blink: bool, look: i32, s: Skin) {
        let x = 22;
        let mut eyes = INK;
        match kind {
            1 => {
                self.bun(37, y + 6, 6, 4, s.fur);
                self.bun(41, y + 2 + phase, 3, 5, s.fur);
                self.bun(43, y + 8 + phase, 4, 2, s.fur);
                self.bun(x - 1, y + 1, 17, 13, s.fur);
                self.oval(x - 1, y + 7, 13, 6, s.cream);
                self.oval(14, y - 6, 4, 1, 0x92DBFF);
                self.bar(21, 5 + phase, 2, 4, 0x62CBFF);
                self.oval(18, 4 + phase, 2, 1, 0x62CBFF);
                self.oval(25, 4 + phase, 2, 1, 0x62CBFF);
            }
            2 => {
                self.bar(21, y - 14, 2, 6, INK);
                self.bun(22, y - 14 + phase, 3, 3, s.accent);
                self.bun(22, y, 17, 9, 0x827CE5);
                self.bun(22, y, 14, 12, s.fur);
                self.bun(22, y, 12, 8, 0x252444);
                eyes = 0x7CF9FF;
            }
            3 => {
                for dx in [-12, -5, 4, 12] {
                    self.bun(x + dx, y - 9 + phase, 4, 4, s.fur);
                }
                self.bar(6, y - 9, 33, 19, INK);
                self.bar(7, y - 8, 31, 17, s.fur);
                self.bar(10, y + 8, 25, 3, s.fur);
                self.bar(10, y - 6, 9, 1, s.cream);
                for dx in [-17, 16] {
                    self.bar(x + dx, y + 2, 3, 5, INK);
                }
            }
            _ => {
                for i in -16i32..=16 {
                    let w = (16 - i.abs()).pow(2) / 18 + 2;
                    self.bar(x - w, y + i, 2 * w + 1, 1, INK);
                    if i.abs() < 16 {
                        self.bar(
                            x - w + 1,
                            y + i,
                            2 * w - 1,
                            1,
                            shade(s.fur, 0xFFA5D3, ((i + 16) / 4) as u32),
                        );
                    }
                }
                self.bun(x, y, 12, 9, 0x5144AD);
                eyes = PAPER;
                self.star(7, y - 9 - phase, 0xA4E8FF);
                self.star(37, y + 8 + phase, 0xFFDA81);
            }
        }
        for dx in [-6, 6] {
            self.oval(x + dx + look, y, 1, if blink { 0 } else { 2 }, eyes);
            self.oval(x + dx * 3 / 2, y + 3, 2, 1, ROSE);
        }
        self.bar(20, y + 3, 5, 1, eyes);
        self.bar(21, y + 4, 3, 1, eyes);
    }
    fn body(&mut self, s: Skin, sway: i32) {
        let shade_fur = shade(s.fur, INK, 2);
        self.bun(12, 42, 10, 3, shade_fur);
        self.bun(5, 40 + sway, 4, 3, s.fur);
        self.oval(9, 42, 4, 1, shade_fur);
        self.bar(4, 39 + sway, 3, 1, s.cream);
        self.bun(23, 35, 13, 11, s.fur);
        self.oval(23, 38, 9, 7, s.cream);
        self.oval(23, 30, 10, 3, shade_fur);
    }

    fn head(&mut self, s: Skin, y: i32, eyes: i32, closed: bool, happy: bool) {
        let dark = shade(s.accent, INK, 3);
        let fur2 = shade(s.fur, INK, 2);
        self.bun(22, y - 1, 16, 14, s.accent);
        self.oval(22, y - 1, 14, 12, INK);
        self.bar(16, y - 14, 7, 1, shade(s.accent, PAPER, 4));
        for x in [11, 33] {
            self.bun(x, y - 8, 4, 4, s.fur);
            self.oval(x, y - 8, 2, 2, fur2);
        }
        self.bun(22, y, 14, 12, s.fur);
        self.bun(22, y + 3, 15, 9, s.fur);
        self.oval(22, y, 13, 11, s.fur);
        self.oval(22, y + 4, 13, 7, s.cream);
        self.oval(22, y + 1, 12, 6, s.fur);
        self.oval(22, y + 6, 8, 5, s.cream);
        self.bar(16, y - 9, 6, 1, shade(s.fur, PAPER, 5));
        self.bar(14, y - 8, 2, 1, shade(s.fur, PAPER, 5));
        // Two ear cups with inner highlights and a short microphone.
        for (x, k) in [(7, -1), (37, 1)] {
            self.bun(x, y, 4, 6, dark);
            self.oval(x - k, y - 1, 2, 4, s.accent);
            self.bar(x - k - 1, y - 3, 1, 3, PAPER);
            self.bar(x - k, y - 4, 2, 1, PAPER);
            self.bar(x + 2 * k, y - 2, 1, 5, s.accent);
        }
        self.bar(8, y + 5, 2, 3, INK);
        self.bar(9, y + 7, 5, 1, INK);
        self.bun(14, y + 7, 2, 1, dark);
        for x in [16, 29] {
            self.bar(x + if x == 16 { -3 } else { 1 }, y + 3, 3, 2, ROSE);
            if closed || happy {
                self.bar(x - 1, y + 1, 4, 1, INK);
                let edge = if happy { 2 } else { 0 };
                self.bar(x - 1, y + edge, 1, 1, INK);
                self.bar(x + 2, y + edge, 1, 1, INK);
            } else {
                self.oval(x + eyes, y, 1, 2, INK);
                self.bar(x + eyes, y - 1, 1, 1, PAPER);
            }
        }
        let x = 23 + eyes;
        self.oval(x, y + 3, 2, 1, INK);
        self.bar(x - 1, y + 2, 2, 1, 0x855B55);
        self.bar(x, y + 4, 1, 2, INK);
        self.bar(x - 2, y + 6, 2, 1, INK);
        self.bar(x + 1, y + 6, 2, 1, INK);
        self.bar(x - 3, y + 5, 1, 1, INK);
        self.bar(x + 3, y + 5, 1, 1, INK);
        if happy {
            self.bar(x - 1, y + 6, 3, 2, INK);
            self.bar(x, y + 7, 1, 1, ROSE);
        }
        for x in [12, 32] {
            self.bar(x, y + 1, 2, 1, INK);
            self.bar(x + 1, y + 5, 2, 1, INK);
        }
    }
    fn hands(&mut self, s: Skin, pose: u8, f: i32) {
        // Lift one logical pixel at a time. Both strides divide the
        // twelve-frame loop, so the last keystroke joins the first.
        let (a, b) = match pose {
            1 if f > 0 => {
                let up = (f % 6 - 2).abs();
                (up, 3 - up)
            }
            2 | 3 if f > 0 => {
                let up = (f % 4 - 1).abs();
                (up, 2 - up)
            }
            _ => (0, 0),
        };
        self.bun(26, 34 - b, 4, 4, s.fur);
        if matches!(pose, 4 | 5 | 7) {
            let swing = [0, 0, -1, -2, -2, -1, 0, 1, 1, 0, -1, 0, 1][f as usize];
            self.bun(11, 33, 4, 4, s.fur);
            self.bun(7 + swing, 30 + swing, 4, 5, s.cream);
            self.oval(7 + swing, 31 + swing, 2, 1, shade(s.fur, INK, 3));
            for dx in [-2, 0, 2] {
                self.bar(7 + swing + dx, 28 + swing, 1, 1, ROSE);
            }
        } else {
            self.bun(16, 35 - a, 5, 4, s.fur);
            self.oval(18, 35 - a, 3, 2, s.cream);
            self.bar(17, 35 - a, 1, 2, shade(s.fur, INK, 2));
            self.bar(19, 35 - a, 1, 2, shade(s.fur, INK, 2));
        }
    }
    fn laptop(&mut self, s: Skin, progress: i32) {
        self.bar(17, 38, 25, 4, INK);
        self.bar(18, 39, 23, 2, shade(s.laptop, INK, 2));
        for i in 0..11 {
            let x = 26 - i / 3;
            self.bar(x, 29 + i, 19, 1, INK);
            if i > 0 && i < 10 {
                self.bar(
                    x + 1,
                    29 + i,
                    17,
                    1,
                    if i == 1 {
                        shade(s.laptop, PAPER, 4)
                    } else {
                        s.laptop
                    },
                );
                self.bar(x + 17, 29 + i, 1, 1, shade(s.laptop, INK, 2));
            }
        }
        for (y, v) in s.badge.iter().enumerate() {
            for i in 0..7 {
                if v & (64 >> i) != 0 {
                    self.bar(30 + i, 32 + y as i32, 1, 1, PAPER);
                }
            }
        }
        self.bar(19, 39, 3, 1, PAPER);
        if progress > 0 {
            self.bar(24, 40, progress, 1, s.accent);
        }
        for x in [16, 36] {
            self.bun(x, 42, 5, 4, s.cream);
            let pad = shade(s.fur, 0x8E5647, 4);
            self.oval(x, 43, 2, 1, pad);
            for dx in [-2, 0, 2] {
                self.bar(x + dx, 41 - (dx == 0) as i32, 1, 1, pad);
            }
        }
    }
    fn shield(&mut self, x: i32, y: i32) {
        // Outlined shield with a closed padlock. The lock stays closed in
        // every frame: calling attention to a request never grants consent.
        for (i, width) in [1, 4, 7, 7, 7, 7, 7, 7, 7, 6, 6, 5, 4, 3, 2, 0]
            .into_iter()
            .enumerate()
        {
            let row = y - 7 + i as i32;
            self.bar(x - width, row, width * 2 + 1, 1, INK);
        }
        for (i, inner) in [1, 4, 6, 6, 6, 6, 6, 5, 5, 4, 3, 2, 1, 0]
            .into_iter()
            .enumerate()
        {
            self.bar(x - inner, y - 6 + i as i32, inner * 2 + 1, 1, APPROVAL);
        }
        self.bar(x - 5, y - 4, 2, 1, PAPER);
        self.bar(x - 1, y - 4, 3, 1, INK);
        self.bar(x - 2, y - 3, 1, 3, INK);
        self.bar(x + 2, y - 3, 1, 3, INK);
        self.bar(x - 3, y - 1, 7, 5, INK);
        self.bar(x, y, 1, 2, APPROVAL);
    }
    fn signal(&mut self, s: Skin, p: u8, f: i32) {
        let rise = [0, 0, 1, 2, 2, 1, 0, 0, 1, 2, 1, 0, 0][f as usize];
        let lift = i32::from(rise != 0);
        match p {
            1 => {
                self.star(41, 10 - lift, s.accent);
            }
            2 | 3 => {
                for (i, (x, y)) in [(1, 6), (36, 4), (38, 19)]
                    .into_iter()
                    .take(p as usize)
                    .enumerate()
                {
                    let y = y - if i % 2 == 0 { lift } else { 1 - lift };
                    self.bar(x, y + 1, 9, 6, INK);
                    self.bar(x + 1, y, 7, 8, INK);
                    self.bar(x + 1, y + 1, 7, 6, if i == 1 { s.laptop } else { s.accent });
                    self.bar(x + 1, y + 2, 7, 1, INK);
                    self.bar(x + 2, y + 4, 2 + (f / 3 + i as i32) % 4, 1, INK);
                    self.bar(x + 2, y + 5, 3, 1, INK);
                }
            }
            4 | 5 => {
                let y = 10 - rise;
                let color = if p == 4 { QUESTION } else { COMPLETE };
                self.bun(39, y, 7, 7, color);
                self.bar(34, y + 5, 4, 3, INK);
                self.bar(35, y + 4, 3, 3, color);
                self.bar(35, y - 4, 1, 2, PAPER);
                if p == 4 {
                    // The isolated dot and curved stem remain distinct at 1×.
                    self.bar(37, y - 5, 5, 2, INK);
                    self.bar(36, y - 4, 2, 3, INK);
                    self.bar(41, y - 4, 2, 4, INK);
                    self.bar(39, y - 1, 3, 2, INK);
                    self.bar(38, y, 2, 2, INK);
                    self.bar(38, y + 3, 2, 2, INK);
                } else {
                    for i in 0..3 {
                        self.bar(35 + i, y + i, 2, 2, INK);
                    }
                    for i in 0..6 {
                        self.bar(37 + i, y + 2 - i, 2, 2, INK);
                    }
                }
                if lift == 1 && p == 5 {
                    self.star(43, 23, color);
                }
            }
            6 => {
                for (x, y, k) in [(32, 10, 4), (39, 3, 6)] {
                    self.bar(x, y, k, 1, 0xA6C9FF);
                    self.bar(x, y + k - 1, k, 1, 0xA6C9FF);
                    for j in 1..k - 1 {
                        self.bar(x + k - 1 - j, y + j, 1, 1, 0xA6C9FF);
                    }
                }
            }
            7 => self.shield(39, 10 - rise),
            _ => {}
        }
    }
    fn star(&mut self, x: i32, y: i32, c: u32) {
        self.bar(x - 1, y - 1, 3, 3, c);
        self.bar(x - 3, y, 7, 1, c);
        self.bar(x, y - 3, 1, 7, c);
        self.bar(x, y, 1, 1, PAPER);
    }
}

pub(super) fn draw(rgba: &mut [u8], s: Skin, pose: u8, frame: u8) {
    rgba.fill(0);
    let p = if pose < super::POSE_COUNT { pose } else { 0 };
    let f = if frame < super::FRAME_COUNT && p != 6 && pose == p {
        i32::from(frame)
    } else {
        0
    };
    let mut a = Sprite(rgba);
    let phase = [0, 0, 1, 1, 1, 0, 0, 0, -1, -1, 0, 0, 0][f as usize];
    let height = match p {
        1..=3 => 19 - i32::from((3..=6).contains(&f)),
        4 | 5 | 7 => 18 - phase,
        6 => 22,
        _ => 19 - phase,
    };
    let look = match p {
        1 => 1,
        2 | 3 if f % 6 < 3 => -1,
        2..=4 | 7 => 1,
        _ => 0,
    };
    let mut s = s;
    let kind = super::skin::character();
    if kind == 0 {
        a.body(s, phase);
        a.head(s, height, look, p == 6 || f == 7, p == 5);
    } else {
        s.fur = companion_color(kind);
        a.companion(kind, height, phase, p == 6 || f == 7, look, s);
    }
    a.hands(s, p, f);
    // This is a keyboard light, not a measured progress bar. Return it
    // smoothly instead of blanking the entire stripe at each loop.
    a.laptop(
        s,
        if (1..=3).contains(&p) {
            15 - 2 * (f - 6).abs()
        } else {
            0
        },
    );
    a.signal(s, p, f);
}

fn companion_color(kind: u8) -> u32 {
    match kind {
        1 => 0x438BFF,
        2 => 0xECF1FF,
        3 => 0xFF9264,
        _ => 0x75B6FF,
    }
}

/// Animated sheet rows use their own timeline; the existing eight task
/// poses remain stable for the HUD, reminders and reduced-motion fallback.
pub(super) fn clip(rgba: &mut [u8], mut s: Skin, row: usize, tick: usize) {
    let f = (1 + tick * 12 / super::CLIP_FRAMES[row]) as u8;
    let kind = super::skin::character();
    if kind != 0 {
        s.fur = companion_color(kind);
    }
    match row {
        1 | 2 | 4 => {
            let mut a = Sprite(rgba);
            let jump = row == 4;
            // A stride has two contacts and two airborne intervals. Offset
            // the forepaws against the feet and keep a trailing tail.
            let stride = if jump {
                0
            } else {
                [5, 3, 0, -3, -5, -3, 0, 3][tick]
            };
            let lift = if jump {
                [0, 3, 5, 3, 0][tick]
            } else {
                [0, 1, 2, 1][tick % 4]
            };
            let y = 35 - lift;
            let gaze = if jump { 0 } else { 2 };
            let shadow = shade(s.fur, INK, 2);
            if kind == 0 {
                a.bun(11, y + 3, 9, 3, shadow);
                a.bun(5, y + 1 - stride / 3, 4, 3, s.fur);
            }
            a.bun(22, y, 11, 9, s.fur);
            a.oval(23, y + 2, 7, 6, s.cream);
            for side in [-1, 1] {
                let x = 22 + side * (7 + stride);
                let foot = y + 8 - (side * stride).max(0) / 2;
                a.bun(x, foot, 4, 3, s.cream);
                a.bar(x - 1, foot + 1, 3, 1, ROSE);
            }
            // Ears and antennae stay inside the tile even at the apex.
            let head = 21 - lift.min(if kind == 2 { 3 } else { 5 });
            if kind == 0 {
                a.head(s, head, gaze, false, jump);
            } else {
                a.companion_head(kind, head, 0, jump && tick == 2, gaze, s);
            }
            for side in [-1, 1] {
                let x = 22 + side * (if jump { 15 } else { 11 - stride });
                let paw = if jump {
                    y - 4 - lift
                } else {
                    y - 1 + side * stride / 3
                };
                a.bun(x, paw, 4, 4, s.fur);
                a.oval(x, paw, 2, 2, s.cream);
            }
            if jump {
                a.star(41, 11 - lift, APPROVAL);
                if lift > 0 {
                    a.star(5, 6 + lift, COMPLETE);
                }
            } else {
                a.bar(2, y - 5, 3 + lift, 1, s.accent);
                a.bar(1, y - 2, 5 - lift, 1, PAPER);
                if row == 2 {
                    // Exact opposite direction, including footfall and gaze.
                    for line in rgba.chunks_exact_mut(96 * 4) {
                        for x in 0..48 {
                            for c in 0..4 {
                                line.swap(4 * x + c, 4 * (95 - x) + c);
                            }
                        }
                    }
                }
            }
        }
        5 => {
            let mut a = Sprite(rgba);
            let drop = [0, 1, 2, 3, 3, 3, 2, 1][tick];
            if kind == 0 {
                a.body(s, 0);
                a.head(s, 19 + drop, 0, true, false);
            } else {
                a.companion(kind, 19 + drop, 0, true, 0, s);
            }
            a.hands(s, 0, 0);
            a.laptop(s, 0);
            a.bun(39, 9 + drop, 6, 6, 0xEA635D);
            for d in -2..=2 {
                a.bar(39 + d, 9 + drop + d, 2, 1, PAPER);
                a.bar(39 - d, 9 + drop + d, 2, 1, PAPER);
            }
            a.oval(13, 23 + tick as i32, 1, 2, QUESTION);
        }
        8 => {
            // Review inspects the work. The padlock belongs exclusively
            // to the live approval signal, never to this optional clip.
            let mut a = Sprite(rgba);
            let look = [-1, 0, 1, 1, 0, -1][tick];
            let dip = [0, 1, 1, 2, 1, 0][tick];
            if kind == 0 {
                a.body(s, 0);
                a.head(s, 19 + dip, look, false, false);
            } else {
                a.companion(kind, 19 + dip, 0, false, look, s);
            }
            a.hands(s, 0, 0);
            a.laptop(s, 0);
            let x = 30 + look * 3;
            let y = 22 + dip;
            for d in 4..=11 {
                a.bar(x + d - 1, y + d - 1, 4, 4, INK);
                a.bar(x + d, y + d, 2, 2, s.accent);
            }
            a.bun(x, y, 8, 8, PAPER);
            a.oval(x, y, 6, 6, shade(QUESTION, PAPER, 3));
            a.oval(x + look, y, 3, 4, INK);
            a.bar(x + look - 1, y - 2, 2, 2, PAPER);
            a.bar(x - 5, y - 3, 2, 1, PAPER);
            a.bun(x + 10, y + 10, 4, 3, s.fur);
        }
        // Idle, wave, wait for an answer, type.
        _ => draw(
            rgba,
            s,
            match row {
                3 => 5,
                6 => 4,
                7 => 1,
                _ => 0,
            },
            f,
        ),
    }
}
