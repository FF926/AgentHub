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
    a.body(s, phase);
    a.head(s, height, look, p == 6 || f == 7, p == 5);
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
