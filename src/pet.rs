//! Small shared rasters for both native surfaces. No desktop handles or timers.
mod art;
pub(crate) mod skin;
const LEN: usize = 96 * 96 * 4;

pub fn render(pose: u8, frame: u8) -> Vec<u8> {
    let mut rgba = vec![0; LEN];
    draw(&mut rgba, pose, frame);
    rgba
}

fn draw(rgba: &mut [u8], pose: u8, frame: u8) {
    art::draw(rgba, skin::skin(), pose, frame);
}

/// Writes the same straight RGBA frame as the Windows renderer, top to bottom.
///
/// # Safety
/// A non-null pointer must be writable for 96 * 96 * 4 bytes for this call.
#[no_mangle]
pub unsafe extern "C" fn hub_pet(pose: u8, frame: u8, rgba: *mut u8) {
    if !rgba.is_null() {
        let _ = std::panic::catch_unwind(|| {
            // SAFETY: the caller provides a temporary, exclusively writable buffer.
            draw(
                unsafe { std::slice::from_raw_parts_mut(rgba, LEN) },
                pose,
                frame,
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn region(rgba: &[u8], x: usize, y: usize, w: usize, h: usize) -> Vec<u8> {
        (y..y + h)
            .flat_map(|j| rgba[4 * (j * 96 + x)..4 * (j * 96 + x + w)].iter().copied())
            .collect()
    }

    #[test]
    fn all_poses_have_distinct_stills_and_valid_pixels_on_both_surfaces() {
        let mut seen = HashSet::new();
        let mut native = vec![255; LEN + 2];
        for pose in 0..=6 {
            assert!(seen.insert(render(pose, 0)));
            for frame in 0..=12 {
                let pixels = render(pose, frame);
                assert_eq!(pixels.len(), LEN);
                assert!(pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|c| matches!(c[3], 0 | 255) && *c != [255, 0, 255, 255]));
                assert!(
                    pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .filter(|c| c[3] == 255)
                        .count()
                        > 3000
                );
                assert!(pixels[..384]
                    .iter()
                    .chain(pixels[LEN - 384..].iter())
                    .all(|b| *b == 0));
                // SAFETY: the region starting at offset 1 has LEN+1 bytes.
                unsafe { hub_pet(pose, frame, native[1..].as_mut_ptr()) };
                assert_eq!(native[1..LEN + 1], pixels);
                assert_eq!((native[0], native[LEN + 1]), (255, 255));
            }
        }
        assert_eq!(render(255, 255), render(0, 0));
    }
    #[test]
    fn paws_blink_and_alert_move_independently_of_laptop_and_feet() {
        let still = render(1, 0);
        let raised = render(1, 2);
        let other = render(1, 5);
        let blink = render(1, 7);
        assert_ne!(
            region(&still, 25, 60, 14, 12),
            region(&other, 25, 60, 14, 12)
        );
        assert_ne!(
            region(&still, 47, 54, 12, 10),
            region(&raised, 47, 54, 12, 10)
        );
        assert_ne!(
            region(&still, 29, 32, 12, 12),
            region(&blink, 29, 32, 12, 12)
        );
        assert_eq!(
            region(&still, 60, 62, 14, 14),
            region(&raised, 60, 62, 14, 14)
        );
        assert_eq!(region(&still, 0, 84, 96, 12), region(&other, 0, 84, 96, 12));
        let alert = render(4, 0);
        let wave = render(4, 3);
        assert_ne!(region(&alert, 2, 50, 17, 14), region(&wave, 2, 50, 17, 14));
        assert_ne!(region(&alert, 69, 8, 21, 16), region(&wave, 69, 8, 21, 16));
        assert_eq!(render(6, 12), render(6, 0));
    }
}
