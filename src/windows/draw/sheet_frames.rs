//! Index the occupied cells once per decoded sheet. Keep the original row
//! numbers, even when a pack leaves a whole action or an interior frame blank.
const SIDE: usize = 96;
const WIDTH: usize = SIDE * 8;
const SIZE: usize = WIDTH * SIDE * 9 * 4;
const MIN_ALPHA: u8 = 96; // Same cutoff as the color-key desktop renderer.

#[derive(Clone, Copy, Default)]
pub(crate) struct SheetFrames {
    columns: [[u8; 8]; 9],
    counts: [u8; 9],
}

impl SheetFrames {
    pub(crate) fn scan(data: &[u8]) -> Self {
        let mut map = Self::default();
        if data.len() != SIZE {
            return map;
        }
        for row in 0..9 {
            for col in 0..8 {
                let occupied = (0..SIDE).any(|dy| {
                    let at = ((row * SIDE + dy) * WIDTH + col * SIDE) * 4;
                    data[at + 3..at + SIDE * 4]
                        .iter()
                        .step_by(4)
                        .any(|&alpha| alpha >= MIN_ALPHA)
                });
                if occupied {
                    map.columns[row][map.counts[row] as usize] = col as u8;
                    map.counts[row] += 1;
                }
            }
        }
        map
    }

    pub(crate) fn has(&self, row: usize) -> bool {
        self.len(row) > 0
    }

    pub(crate) fn len(&self, row: usize) -> usize {
        self.counts.get(row).copied().unwrap_or(0) as usize
    }

    pub(crate) fn first(&self) -> usize {
        self.counts
            .iter()
            .position(|&count| count != 0)
            .unwrap_or(0)
    }

    pub(crate) fn resolve(&self, row: usize) -> usize {
        if self.has(row) {
            row
        } else {
            self.first()
        }
    }

    pub(crate) fn tile(&self, data: &[u8], row: usize, frame: u8) -> Option<Vec<u8>> {
        let row = self.resolve(row);
        if data.len() != SIZE || !self.has(row) {
            return None;
        }
        let index = frame.saturating_sub(1) as usize % self.len(row);
        let col = self.columns[row][index] as usize;
        let mut pixels = Vec::with_capacity(SIDE * SIDE * 4);
        for y in 0..SIDE {
            let at = ((row * SIDE + y) * WIDTH + col * SIDE) * 4;
            pixels.extend_from_slice(&data[at..at + SIDE * 4]);
        }
        for p in pixels.chunks_exact_mut(4) {
            if p[3] < MIN_ALPHA {
                p[3] = 0;
            }
        }
        Some(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_actions_keep_names_and_loop_across_only_visible_frames() {
        let mut data = vec![0; SIZE];
        for (row, col, color) in [(1, 2, 10), (1, 7, 11), (8, 3, 12)] {
            let at = (row * SIDE * WIDTH + col * SIDE) * 4;
            data[at..at + 4].copy_from_slice(&[color, 0, 0, 255]);
        }
        let map = SheetFrames::scan(&data);
        assert!(!map.has(0));
        assert_eq!(map.first(), 1);
        assert_eq!(map.len(1), 2);
        assert_eq!(map.len(8), 1);
        assert_eq!(map.tile(&data, 0, 0).unwrap()[0], 10);
        assert_eq!(map.tile(&data, 1, 2).unwrap()[0], 11);
        assert_eq!(map.tile(&data, 1, 3).unwrap()[0], 10);
        assert_eq!(map.tile(&data, 8, 5).unwrap()[0], 12);
        assert!(map.tile(&[], 1, 2).is_none());
        assert!(SheetFrames::default().tile(&data, 8, 1).is_none());
    }
}
