//! Seven user-facing states share nine clips. Keep these choices local to
//! AgentHub; neither an imported pack nor a preview can change task state.
use super::*;
use agenthub::pet::packs;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

pub(crate) const MOODS: [&str; 7] = ["空闲", "进行中", "等待中", "完成", "庆祝", "睡眠", "升级"];
pub(crate) const SHEET_ACTIONS: [&str; 9] = [
    "待机",
    "向右跑",
    "向左跑",
    "挥手",
    "跳跃",
    "失败",
    "等待",
    "工作",
    "审阅",
];
const CHARACTERS: [(&str, &str); 5] = [
    ("otter", "水獭"),
    ("whale", "大肥鱼"),
    ("code", "小码"),
    ("orange", "橘团"),
    ("twins", "双星"),
];
// Keep the original five slots in place when loading old profiles.
const DEFAULTS: [usize; MOODS.len()] = [0, 7, 6, 3, 4, 0, 4];
pub(crate) const FRAMES: [usize; 9] = agenthub::pet::CLIP_FRAMES;

#[derive(Default)]
struct Profile {
    key: String,
    name: String,
    path: Option<PathBuf>,
    clips: [Option<usize>; MOODS.len()],
}
thread_local! {
    static ACTIVE: RefCell<Profile> = RefCell::new(Profile::default());
    static CHARACTER: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn native_sleep(mood: usize) -> bool {
    mood == 5 && !has_sheet() && !animated_sleep()
}

pub(crate) fn animated_sleep() -> bool {
    ACTIVE.with(|p| p.borrow().clips[5].is_some())
}

pub(crate) fn select_character(snapshot: &Value) -> bool {
    let id = snapshot["pet"]["display"]["character"]
        .as_u64()
        .filter(|v| *v < CHARACTERS.len() as u64)
        .unwrap_or(0) as usize;
    CHARACTER.replace(id) != id
}

pub(crate) fn builtin_name() -> &'static str {
    CHARACTERS[CHARACTER.get()].1
}

fn profile_path(key: &str) -> Option<PathBuf> {
    Some(
        sheet_path()?
            .with_file_name("pet-clips")
            .join(format!("{key}.json")),
    )
}

fn write(profile: &Profile) -> Option<()> {
    let file = profile_path(&profile.key)?;
    std::fs::create_dir_all(file.parent()?).ok()?;
    let value = json!({"clips":profile.clips,"name":profile.name,"path":profile.path});
    std::fs::write(file, value.to_string()).ok()
}

fn saved_clips(data: &Value) -> [Option<usize>; MOODS.len()] {
    std::array::from_fn(|i| {
        data["clips"][i]
            .as_u64()
            .filter(|n| *n < FRAMES.len() as u64)
            .map(|n| n as usize)
    })
}

pub(crate) fn load(bytes: Option<&[u8]>, pack: Option<&packs::Pack>, restore: bool) {
    // Key by content, not a remote slug or display name. Switching apps or
    // directories therefore keeps the same individual pet's assignments.
    let key = bytes.map_or_else(
        || CHARACTERS[CHARACTER.get()].0.to_owned(),
        |b| format!("{:x}", Sha256::digest(b)),
    );
    let saved: Option<Value> = profile_path(&key)
        .and_then(|p| bounded_bytes(&p))
        .and_then(|v| serde_json::from_slice(&v).ok());
    let mut profile = Profile {
        key,
        ..Default::default()
    };
    if let Some(data) = saved {
        profile.clips = saved_clips(&data);
        profile.name = data["name"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(64)
            .collect();
        profile.path = data["path"].as_str().map(PathBuf::from);
    } else if restore && bytes.is_some() {
        if let Some(v) = sheet_path().and_then(|p| bounded_bytes(&p.with_extension("action"))) {
            if v.len() == 1 && v[0] < 9 {
                profile.clips[0] = Some(v[0] as usize);
            }
        }
    }
    if let Some(p) = pack {
        profile.name.clone_from(&p.name);
        profile.path = Some(p.path.clone());
        let _ = write(&profile);
    }
    ACTIVE.with(|p| *p.borrow_mut() = profile);
}

pub(crate) fn selection() -> (String, Option<PathBuf>) {
    ACTIVE.with(|p| {
        let profile = p.borrow();
        (profile.name.clone(), profile.path.clone())
    })
}

pub(crate) fn assign(mood: usize, row: Option<usize>) -> Result<(), &'static str> {
    if mood >= MOODS.len() || row.is_some_and(|r| frame_count(r) == 0) {
        return Err("当前宠物没有这个动作。");
    }
    ACTIVE.with(|p| {
        let mut profile = p.borrow_mut();
        let old = profile.clips;
        profile.clips[mood] = row;
        if write(&profile).is_none() {
            profile.clips = old;
            return Err("无法保存动作设置。");
        }
        Ok(())
    })
}

pub(crate) fn clip(mood: usize) -> usize {
    let row = ACTIVE.with(|p| p.borrow().clips[mood].unwrap_or(DEFAULTS[mood]));
    SHEET_FRAMES.get().map_or(row, |map| map.resolve(row))
}

pub(crate) fn frame_count(row: usize) -> usize {
    SHEET_FRAMES
        .get()
        .map_or_else(|| FRAMES.get(row).copied().unwrap_or(0), |map| map.len(row))
}

pub(crate) fn pixels(row: usize, frame: u8) -> Vec<u8> {
    SHEET.with(|v| {
        let sheet = v.borrow();
        if sheet.is_empty() {
            agenthub::pet::render_clip(row, frame.saturating_sub(1) as usize)
        } else {
            SHEET_FRAMES
                .get()
                .and_then(|map| map.tile(&sheet, row, frame))
                .unwrap_or_default()
        }
    })
}

fn mood(pose: u8, animated: bool, elapsed: u128) -> Option<usize> {
    match pose {
        0 => Some(0),
        1..=3 => Some(1),
        4 | 7 => Some(2),
        5 if animated && elapsed < 3000 => Some(4),
        5 => Some(3),
        6 => Some(5),
        _ => None,
    }
}

// Reuse the monotonic clock and the core's explicit completion cue. Sleep,
// mute, reduced motion and one-shot eco policy all outrank clip choices.
pub(crate) fn sample(
    (pose, frame, delay): (u8, u8, Option<u32>),
    elapsed: u128,
    auto: bool,
) -> (Option<usize>, u8, Option<u32>) {
    let Some(state) = mood(pose, frame != 0, elapsed) else {
        return (None, frame, delay);
    };
    let custom = ACTIVE.with(|p| p.borrow().clips[state]);
    let sheet = has_sheet();
    // Preserve native concurrency, approval and question variants until
    // the user explicitly binds a clip to that state.
    if !sheet && custom.is_none() && (state < 3 || state == 5) {
        return (None, frame, delay);
    }
    let row = clip(state);
    if pose == 6 {
        // Native snoozing is one still. Other sleep clips run at 2 fps
        // without restarting the idle clock or delaying a wake/cue.
        if !auto || custom.is_none() {
            return (Some(row), 0, None);
        }
        let t = elapsed
            .checked_sub(kinetics::SLEEP_AFTER_MS)
            .unwrap_or(elapsed);
        let count = frame_count(row);
        return (
            Some(row),
            (t / 500 % count as u128) as u8 + 1,
            Some((500 - t % 500) as u32),
        );
    }
    if !auto || (pose != 0 && frame == 0) {
        return (Some(row), frame, delay);
    }
    let count = frame_count(row);
    let ms = if !sheet {
        80
    } else if row == 0 {
        320
    } else {
        125
    };
    let t = if state == 3 {
        elapsed.saturating_sub(3000)
    } else {
        elapsed
    };
    let index = (t / ms % count as u128) as u8 + 1;
    let mut next = (ms - t % ms) as u32;
    if state == 4 {
        next = next.min((3000 - elapsed) as u32);
    }
    if pose == 0 {
        next = next.min(delay.unwrap_or(next));
    }
    (Some(row), index, Some(next))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builtin_labels_and_profiles_follow_the_selected_character() {
        let mut keys = std::collections::HashSet::new();
        for (i, (key, name)) in CHARACTERS.iter().enumerate() {
            let snapshot = json!({"pet":{"display":{"character":i}}});
            select_character(&snapshot);
            assert_eq!(builtin_name(), *name);
            assert!(keys.insert(*key));
            assert!(!select_character(&snapshot));
        }
        select_character(&Value::Null);
        assert_eq!(builtin_name(), "水獭");
    }
    #[test]
    fn confirmed_completion_celebrates_without_triggering_manual_mood() {
        assert_eq!(mood(5, true, 2999), Some(4));
        assert_eq!(mood(5, true, 3000), Some(3));
        assert_eq!(mood(5, false, 0), Some(3));
        assert_eq!(mood(6, false, 0), Some(5));
        for pose in 0..8 {
            assert_ne!(mood(pose, true, 0), Some(6));
        }
    }
    #[test]
    fn legacy_profiles_and_named_actions_remain_compatible() {
        let saved = saved_clips(&json!({"clips":[1,2,3,4,5]}));
        assert_eq!(
            saved,
            [Some(1), Some(2), Some(3), Some(4), Some(5), None, None]
        );
        assert_eq!(saved_clips(&json!({"clips":saved})), saved);
        let extended = saved_clips(&json!({"clips":[0,1,2,3,4,5,6]}));
        assert_eq!(extended[5], Some(5));
        assert_eq!(extended[6], Some(6));
        assert_eq!(DEFAULTS, [0, 7, 6, 3, 4, 0, 4]);
        assert_eq!(
            SHEET_ACTIONS
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            9
        );
        assert!(SHEET_ACTIONS.iter().all(|name| !name.is_empty()));
    }
    #[test]
    fn animated_sleep_caps_at_two_fps_until_woken() {
        let mut clock = kinetics::PetClock::default();
        let start = std::time::Instant::now();
        let at = |ms| start + std::time::Duration::from_millis(ms);
        clock.observe(start, 0, "", kinetics::Mode::Auto);
        ACTIVE.with(|p| p.borrow_mut().clips[5] = Some(1));
        assert_eq!(clock.sample(at(44_999)), (0, 0, Some(1)));
        for (ms, frame, delay) in [(45_000, 1, 500), (45_499, 1, 1), (45_500, 2, 500)] {
            let now = at(ms);
            assert_eq!(
                sample(clock.sample(now), clock.elapsed_ms(now), true),
                (Some(1), frame, Some(delay))
            );
        }
        assert_eq!(
            sample(clock.sample(at(45_000)), 45_000, false),
            (Some(1), 0, None)
        );
        assert!(clock.wake(at(46_000)));
        assert_eq!(clock.sample(at(46_000)), (0, 0, Some(45_000)));
        ACTIVE.with(|p| *p.borrow_mut() = Profile::default());
    }
    #[test]
    fn bindings_preserve_native_variants_sleep_and_motion_policy() {
        assert_eq!(sample((7, 1, Some(80)), 80, true), (None, 1, Some(80)));
        ACTIVE.with(|p| p.borrow_mut().clips[2] = Some(3));
        for pose in [4, 7] {
            assert_eq!(
                sample((pose, 1, Some(80)), 80, true),
                (Some(3), 2, Some(80))
            );
            assert_eq!(sample((pose, 0, None), 0, false), (Some(3), 0, None));
        }
        assert!(native_sleep(5));
        assert_eq!(sample((6, 0, None), 45000, true), (None, 0, None));
        for row in 0..9 {
            ACTIVE.with(|p| p.borrow_mut().clips[5] = Some(row));
            assert!(!native_sleep(5));
            let elapsed = 45_000 + 500 * FRAMES[row] as u128;
            assert_eq!(
                sample((6, 0, None), elapsed, true),
                (Some(row), 1, Some(500))
            );
        }
        ACTIVE.with(|p| *p.borrow_mut() = Profile::default());
    }
    #[test]
    fn native_preview_wraps_without_falling_back_to_the_still() {
        for row in 0..9 {
            let count = FRAMES[row] as u8;
            assert_eq!(pixels(row, 1), pixels(row, count + 1));
            assert_eq!(pixels(row, count), pixels(row, count * 2));
        }
    }
}
