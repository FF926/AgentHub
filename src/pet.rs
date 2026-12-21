//! Small shared rasters for both native surfaces. No desktop handles or timers.
mod art;
pub mod packs;
pub(crate) mod skin;

/// Width and height of the RGBA frame, in pixels.
pub const SIDE: usize = 96;
/// Pose indices 0–7. See docs/pet-contract.md before extending this range.
pub const POSE_COUNT: u8 = 8;
/// One still followed by 12 motion samples.
pub const FRAME_COUNT: u8 = 13;
const LEN: usize = SIDE * SIDE * 4;

/// Frame counts for AgentPet/Codex sprite rows, in display order.
pub const CLIP_FRAMES: [usize; 9] = [6, 8, 8, 4, 5, 8, 6, 6, 6];

/// A clip is independent of the hub's live pose. Previewing a failure,
/// for example, never publishes a task failure.
pub fn render_clip(row: usize, tick: usize) -> Vec<u8> {
    let mut rgba = vec![0; LEN];
    let row = if row < CLIP_FRAMES.len() { row } else { 0 };
    let count = CLIP_FRAMES[row];
    art::clip(&mut rgba, skin::skin(), row, tick % count);
    rgba
}

/// # Safety
/// Non-null rgba points to a writable 96 × 96 straight RGBA frame.
#[no_mangle]
pub unsafe extern "C" fn hub_pet_clip(row: u8, tick: u8, rgba: *mut u8) {
    if !rgba.is_null() {
        let _ = std::panic::catch_unwind(|| {
            let frame = render_clip(row.into(), tick.into());
            unsafe { std::ptr::copy_nonoverlapping(frame.as_ptr(), rgba, LEN) };
        });
    }
}

/// Return straight RGBA bytes. Frame 0 is the reduced-motion still.
/// Unknown poses use idle, and an unknown frame selects the still.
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

    #[test]
    fn all_nine_clips_move_loop_and_match_the_swift_surface() {
        let mut shapes = HashSet::new();
        for (row, count) in CLIP_FRAMES.into_iter().enumerate() {
            let first = render_clip(row, 0);
            assert!(shapes.insert(first.clone()), "duplicate row {row}");
            assert_eq!(first, render_clip(row, count));
            let mut moved = false;
            for tick in 0..count {
                let frame = render_clip(row, tick);
                let mut native = vec![0; LEN];
                unsafe { hub_pet_clip(row as u8, tick as u8, native.as_mut_ptr()) };
                assert_eq!(native, frame);
                assert!(frame.chunks_exact(4).any(|p| p[3] != 0));
                moved |= frame != first;
            }
            assert!(moved, "row {row} cannot be a single still");
        }
    }

    fn region(rgba: &[u8], x: usize, y: usize, w: usize, h: usize) -> Vec<u8> {
        (y..y + h)
            .flat_map(|j| rgba[4 * (j * 96 + x)..4 * (j * 96 + x + w)].iter().copied())
            .collect()
    }

    #[test]
    fn all_poses_have_distinct_stills_and_valid_pixels_on_both_surfaces() {
        let mut seen = HashSet::new();
        let mut native = vec![255; LEN + 2];
        for pose in 0..POSE_COUNT {
            assert!(seen.insert(render(pose, 0)));
            for frame in 0..FRAME_COUNT {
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
    }
    #[test]
    fn unknown_poses_and_frames_fall_back_to_a_still() {
        for pose in [POSE_COUNT, 255] {
            for frame in [0, 4, FRAME_COUNT, 255] {
                assert_eq!(render(pose, frame), render(0, 0));
            }
        }
        for pose in 0..POSE_COUNT {
            for frame in [FRAME_COUNT, 255] {
                assert_eq!(render(pose, frame), render(pose, 0));
            }
        }
    }
    #[test]
    fn task_signals_are_distinct_even_in_still_and_power_saving_frames() {
        for frame in [0, 2, 6, 10] {
            let mut shapes = HashSet::new();
            for (pose, color) in [
                (4, [0x7B, 0xC3, 0xFF, 255]),
                (5, [0x52, 0xE5, 0xAD, 255]),
                (7, [0xFF, 0xC0, 0x56, 255]),
            ] {
                let pixels = render(pose, frame);
                // The entire status mark fits opposite the native count badge.
                let mask: Vec<bool> = region(&pixels, 64, 2, 30, 36)
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| *p == color)
                    .collect();
                assert!(mask.iter().filter(|&&v| v).count() >= 240);
                assert!(shapes.insert(mask));
                let raised = region(&pixels, 2, 50, 17, 14);
                assert_ne!(raised, region(&render(0, 0), 2, 50, 17, 14));
            }
        }
        for frame in 0..FRAME_COUNT {
            assert_eq!(render(6, frame), render(6, 0));
        }
    }
    #[test]
    fn looping_motion_does_not_snap_the_head_or_flash_the_laptop_at_the_seam() {
        for pose in [1, 2, 3, 4, 5, 7] {
            let first = render(pose, 1);
            let last = render(pose, FRAME_COUNT - 1);
            // Hands may move one logical pixel on the downbeat, but
            // the face and status icons must not jump at the seam.
            assert_eq!(region(&first, 0, 0, 96, 46), region(&last, 0, 0, 96, 46));
            let changed_pixels = |a: &[u8], b: &[u8]| {
                a.as_chunks::<4>()
                    .0
                    .iter()
                    .zip(b.as_chunks::<4>().0)
                    .filter(|(l, r)| l != r)
                    .count()
            };
            let diff = changed_pixels(&first, &last);
            assert!(
                (1..=320).contains(&diff),
                "pose {pose} changed {diff} pixels"
            );
            let light = |frame: &[u8]| region(frame, 48, 80, 30, 2);
            // At most two logical pixels of the keyboard light change.
            assert!(changed_pixels(&light(&first), &light(&last)) <= 8);
        }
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
