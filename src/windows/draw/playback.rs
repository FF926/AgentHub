//! Five user-facing states share nine clips. Keep these choices local to
//! AgentHub; neither an imported pack nor a preview can change task state.
use super::*;
use agenthub::pet::packs;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

pub(crate) const MOODS: [&str; 5] = ["空闲", "进行中", "等待中", "完成", "庆祝"];
const CHARACTERS: [(&str, &str); 5] = [
    ("otter", "水獭"),
    ("whale", "大肥鱼"),
    ("code", "小码"),
    ("orange", "橘团"),
    ("twins", "双星"),
];
const DEFAULTS: [usize; 5] = [0, 7, 6, 3, 4];
const NATIVE: [u8; 9] = [0, 1, 2, 5, 5, 7, 4, 3, 6];
pub(crate) const FRAMES: [usize; 9] = [6, 8, 8, 4, 5, 8, 6, 6, 6];

#[derive(Default)]
struct Profile {
    key: String,
    name: String,
    path: Option<PathBuf>,
    clips: [Option<usize>; 5],
}
thread_local! {
    static ACTIVE: RefCell<Profile> = RefCell::new(Profile::default());
    static CHARACTER: Cell<usize> = const { Cell::new(0) };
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
        for (i, slot) in profile.clips.iter_mut().enumerate() {
            *slot = data["clips"][i]
                .as_u64()
                .filter(|n| *n < 9)
                .map(|n| n as usize);
        }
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
    ACTIVE.with(|p| p.borrow().clips[mood].unwrap_or(DEFAULTS[mood]))
}

pub(crate) fn pixels(row: usize, frame: u8) -> Vec<u8> {
    SHEET.with(|v| {
        let sheet = v.borrow();
        if sheet.is_empty() {
            let stride = if row == 4 { 2 } else { 1 };
            let frame = if frame == 0 {
                0
            } else {
                ((frame - 1) % 12) * stride % 12 + 1
            };
            agenthub::pet::render(NATIVE[row], frame)
        } else {
            tile(&sheet, row, frame).unwrap_or_default()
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
    if !sheet && custom.is_none() && state < 3 {
        return (None, frame, delay);
    }
    let row = custom.unwrap_or(DEFAULTS[state]);
    if !auto || (pose != 0 && frame == 0) {
        return (Some(row), frame, delay);
    }
    let count = if sheet { FRAMES[row] } else { 12 };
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
    fn confirmed_completion_celebrates_once_and_no_other_state_does() {
        assert_eq!(mood(5, true, 2999), Some(4));
        assert_eq!(mood(5, true, 3000), Some(3));
        assert_eq!(mood(5, false, 0), Some(3));
        for pose in [0, 1, 2, 3, 4, 6, 7] {
            assert_ne!(mood(pose, true, 0), Some(4));
        }
        assert_eq!(mood(6, true, 0), None);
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
        assert_eq!(sample((6, 0, None), 45000, true), (None, 0, None));
        ACTIVE.with(|p| *p.borrow_mut() = Profile::default());
    }
    #[test]
    fn native_preview_wraps_without_falling_back_to_the_still() {
        for row in 0..9 {
            assert_eq!(pixels(row, 1), pixels(row, 13));
            assert_eq!(pixels(row, 12), pixels(row, 120));
        }
    }
}
