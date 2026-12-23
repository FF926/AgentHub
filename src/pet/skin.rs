//! A skin is data only. Validate and copy it at import. The rendering path
//! only reads a small palette in memory, never a file or a JSON string.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

const MAX: u64 = 16 * 1024;
const INVALID: &str = "皮肤格式无效。请检查版本、名称、四个颜色和 7×5 徽章。";
const LOCAL: &str = "请选择不超过 16 KiB 的本地普通 JSON 文件。";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Skin {
    pub fur: u32,
    pub cream: u32,
    pub accent: u32,
    pub laptop: u32,
    pub badge: [u8; 5],
}

const CLASSIC: Skin = Skin {
    fur: 0xF2D6B6,
    cream: 0xFFF4E4,
    accent: 0x1ADBC9,
    laptop: 0x819EF1,
    badge: [8, 127, 62, 28, 54],
};
const OCEAN: Skin = Skin {
    fur: 0x9ECBE6,
    cream: 0xF0FCFF,
    accent: 0x42DAEE,
    laptop: 0x376994,
    badge: [0, 34, 85, 34, 0],
};
const BERRY: Skin = Skin {
    fur: 0xEFA5BC,
    cream: 0xFFECDF,
    accent: 0xF870A0,
    laptop: 0x854B84,
    badge: [54, 127, 62, 28, 8],
};

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    version: u8,
    name: String,
    fur: String,
    cream: String,
    accent: String,
    laptop: String,
    badge: [u8; 5],
}

fn color(s: &str) -> Result<u32, &'static str> {
    let hex = s.strip_prefix('#').ok_or(INVALID)?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(INVALID);
    }
    let n = u32::from_str_radix(hex, 16).map_err(|_| INVALID)?;
    if n == 0xFF00FF {
        return Err("不能使用 Windows 透明色 #FF00FF。");
    }
    Ok(n)
}

impl Pack {
    fn palette(&self) -> Result<Skin, &'static str> {
        if self.version != 1
            || !(1..=24).contains(&self.name.chars().count())
            || self.name.trim() != self.name
            || !self
                .name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '·' | '-' | '_'))
            || self.badge.iter().any(|&n| n > 127)
        {
            return Err(INVALID);
        }
        Ok(Skin {
            fur: color(&self.fur)?,
            cream: color(&self.cream)?,
            accent: color(&self.accent)?,
            laptop: color(&self.laptop)?,
            badge: self.badge,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Theme {
    Classic,
    Ocean,
    Berry,
    Custom,
}
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Auto,
    Eco,
    Reduced,
}
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Effect {
    Off,
    Bounce,
    Breathe,
}
/// Notification preferences share the atomic local profile, but the skin
/// importer only accepts Pack. A palette cannot change alert policy.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct Notifications {
    effect: Effect,
    banner: bool,
    popup: bool,
    sound: bool,
    popup_waiting: bool,
    popup_done: bool,
    show_counts: bool,
    show_usage: bool,
    island: bool,
}
impl Notifications {
    const DEFAULT: Self = Self {
        effect: Effect::Breathe,
        banner: true,
        popup: true,
        sound: true,
        popup_waiting: true,
        popup_done: true,
        show_counts: true,
        show_usage: false,
        island: true,
    };
    fn update(&mut self, j: &Value) -> Result<(), &'static str> {
        let bad = "请选择一项有效的通知设置。";
        let obj = j.as_object().filter(|obj| obj.len() == 2).ok_or(bad)?;
        let (key, v) = obj.iter().find(|(k, _)| k.as_str() != "op").ok_or(bad)?;
        let option = match key.as_str() {
            "effect" => {
                self.effect = serde_json::from_value(v.clone()).map_err(|_| bad)?;
                return Ok(());
            }
            "popup" => &mut self.popup,
            "banner" => &mut self.banner,
            "sound" => &mut self.sound,
            "popupWaiting" => &mut self.popup_waiting,
            "popupDone" => &mut self.popup_done,
            "showCounts" => &mut self.show_counts,
            "showUsage" => &mut self.show_usage,
            "island" => &mut self.island,
            _ => return Err(bad),
        };
        *option = v.as_bool().ok_or(bad)?;
        Ok(())
    }
}
impl Default for Notifications {
    fn default() -> Self {
        Self::DEFAULT
    }
}

pub(crate) fn notifications() -> Value {
    json!(state().current.notifications)
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    display: DisplayOptions,
    #[serde(default)]
    notifications: Notifications,
    // Older profiles wrote popupDone=false even when the user never touched
    // notifications. Apply the new direct-reply default once per profile.
    #[serde(default)]
    reply_popup_version: u8,
    version: u8,
    theme: Theme,
    mode: Mode,
    custom: Option<Pack>,
}

impl Settings {
    const DEFAULT: Self = Self {
        notifications: Notifications::DEFAULT,
        reply_popup_version: 1,
        display: DisplayOptions::DEFAULT,
        version: 1,
        theme: Theme::Classic,
        mode: Mode::Auto,
        custom: None,
    };

    fn migrate_reply_popup(&mut self) {
        if self.reply_popup_version == 0 {
            if self.notifications.popup && self.notifications.popup_waiting {
                self.notifications.popup_done = true;
            }
            self.reply_popup_version = 1;
        }
    }

    fn palette(&self) -> Result<Skin, &'static str> {
        if self.version != 1 {
            return Err(INVALID);
        }
        let custom = self.custom.as_ref().map(Pack::palette).transpose()?;
        match self.theme {
            Theme::Classic => Ok(CLASSIC),
            Theme::Ocean => Ok(OCEAN),
            Theme::Berry => Ok(BERRY),
            Theme::Custom => custom.ok_or("请先导入自定义皮肤。"),
        }
    }
    fn name(&self) -> &str {
        match self.theme {
            Theme::Classic => "经典",
            Theme::Ocean => "海洋",
            Theme::Berry => "莓果",
            Theme::Custom => self.custom.as_ref().map_or("自定义", |p| &p.name),
        }
    }
    fn update(&mut self, request: &Value) -> Result<(), &'static str> {
        if request["op"] == "displaySettings" {
            return self.display.update(request);
        }
        if request["op"] == "notificationSettings" {
            return self.notifications.update(request);
        }
        const ONE: &str = "请一次只修改一项桌宠设置。";
        if request["op"] != "petSettings" || request.as_object().is_none_or(|obj| obj.len() != 2) {
            return Err(ONE);
        }
        if let Some(value) = request.get("mode").filter(|v| v.is_string()) {
            self.mode = serde_json::from_value(value.clone()).map_err(|_| "未知的动效模式。")?;
        } else if let Some(value) = request.get("theme").filter(|v| v.is_string()) {
            self.theme = serde_json::from_value(value.clone()).map_err(|_| "未知的桌宠主题。")?;
        } else if let Some(value) = request.get("importPath") {
            let path = Path::new(value.as_str().ok_or(LOCAL)?);
            self.custom = Some(read_object(path)?);
            self.theme = Theme::Custom;
        } else if request["reset"] == true {
            self.theme = Theme::Classic;
            self.mode = Mode::Auto;
            self.display.character = 0;
            self.display.action = 0;
        } else {
            return Err(ONE);
        }
        Ok(())
    }
}

// Serialize mutations, but never hold the render lock during a filesystem call.
struct State {
    current: Settings,
    before_demo: Option<Settings>,
    palette: Skin,
    revision: u64,
}
static STATE: Mutex<State> = Mutex::new(State {
    current: Settings::DEFAULT,
    before_demo: None,
    palette: CLASSIC,
    revision: 0,
});
static UPDATES: Mutex<bool> = Mutex::new(false); // whether the saved profile has been loaded

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn commit(s: &mut State, settings: Settings, palette: Skin) {
    if s.current != settings {
        s.current = settings;
        s.palette = palette;
        s.revision += 1;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct DisplayOptions {
    notch: u8,
    dots: u8,
    material: u8,
    breath_size: u8,
    breath_when: u8,
    character: u8,
    action: u8,
    enter: u8,
    leave: u8,
    dismiss: u8,
    system: u8,
}
impl Default for DisplayOptions {
    fn default() -> Self {
        Self::DEFAULT
    }
}
impl DisplayOptions {
    const DEFAULT: Self = Self {
        notch: 1,
        dots: 1,
        material: 0,
        breath_size: 1,
        breath_when: 1,
        character: 0,
        action: 0,
        enter: 0,
        leave: 0,
        dismiss: 0,
        system: 0,
    };
    fn update(&mut self, j: &Value) -> Result<(), &'static str> {
        let bad = "未知的显示选项或超出范围。";
        let obj = j.as_object().filter(|o| o.len() == 2).ok_or(bad)?;
        let (k, v) = obj.iter().find(|(k, _)| k.as_str() != "op").ok_or(bad)?;
        let (dest, max) = match k.as_str() {
            "notch" => (&mut self.notch, 1),
            "dots" => (&mut self.dots, 1),
            "material" => (&mut self.material, 2),
            "breath_size" => (&mut self.breath_size, 2),
            "breath_when" => (&mut self.breath_when, 3),
            "character" => (&mut self.character, 4),
            "action" => (&mut self.action, 3),
            "enter" => (&mut self.enter, 3),
            "leave" => (&mut self.leave, 3),
            "dismiss" => (&mut self.dismiss, 3),
            "system" => (&mut self.system, 1),
            _ => return Err(bad),
        };
        *dest = v.as_u64().filter(|n| *n <= max).ok_or(bad)? as u8;
        Ok(())
    }
}

pub(super) fn character() -> u8 {
    state().current.display.character
}

pub(super) fn skin() -> Skin {
    state().palette
}

pub(crate) fn snapshot() -> Value {
    let s = state();
    let p = &s.current;
    json!({"display":p.display,"theme":p.theme, "name":p.name(), "mode":p.mode, "revision":s.revision, "hasCustom":p.custom.is_some()})
}

pub(crate) fn load() {
    load_once(&mut UPDATES.lock().unwrap_or_else(|e| e.into_inner()));
}

fn load_once(loaded: &mut bool) {
    if *loaded {
        return;
    }
    *loaded = true;
    let Ok(path) = preferences() else { return };
    let Ok(mut p) = read_object::<Settings>(&path) else {
        return;
    };
    p.migrate_reply_popup();
    let Ok(palette) = p.palette() else { return };
    let mut s = state();
    if s.before_demo.is_some() {
        s.before_demo = Some(p);
    } else {
        commit(&mut s, p, palette);
    }
}

pub(crate) fn configure(j: &Value) -> Result<(), String> {
    let mut loaded = UPDATES.lock().unwrap_or_else(|e| e.into_inner());
    // A stdio command can arrive before init. Preserve a saved custom pack
    // when the first operation only changes the animation mode.
    if state().before_demo.is_none() {
        load_once(&mut loaded);
    }
    let (mut next, preview) = {
        let s = state();
        (s.current.clone(), s.before_demo.is_some())
    };
    next.update(j)?;
    let palette = next.palette()?;
    if !preview {
        save(&next).map_err(|_| "偏好设置保存失败，原设置已保留。")?;
    }
    commit(&mut state(), next, palette);
    Ok(())
}

pub(crate) fn demo(on: bool) {
    let _update = UPDATES.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = state();
    if on {
        if s.before_demo.is_none() {
            s.before_demo = Some(s.current.clone());
        }
    } else if let Some(p) = s.before_demo.take() {
        let palette = p.palette().unwrap_or(CLASSIC);
        commit(&mut s, p, palette);
    }
}

fn preferences() -> io::Result<PathBuf> {
    Ok(crate::ipc::location()?.join("companion.json"))
}

fn save(settings: &Settings) -> io::Result<()> {
    let path = preferences()?;
    if !local_path(&path) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    match path.symlink_metadata() {
        Ok(m) if !regular(&m) => return Err(io::ErrorKind::InvalidInput.into()),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let n = getrandom::u64().map_err(|_| io::ErrorKind::Other)?;
    let temp = path.with_file_name(format!("companion-{n:016x}.tmp"));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = (|| {
        file.write_all(&serde_json::to_vec_pretty(settings)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn regular(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    meta.is_file()
}

fn local_path(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    if !path.is_absolute()
        || raw.starts_with("//")
        || raw.len() > 4096
        || raw.chars().any(char::is_control)
        || path.components().any(|c| c == Component::ParentDir)
    {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use std::path::Prefix;
        use windows_sys::Win32::Storage::FileSystem::{
            GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT,
        };
        let Some(Component::Prefix(p)) = path.components().next() else {
            return false;
        };
        let Prefix::Disk(letter) = p.kind() else {
            return false;
        };
        if raw[2..].contains(':') {
            return false;
        }
        let root = [letter as u16, 58, 92, 0];
        // SAFETY: nul-terminated drive root. Accept local removable, fixed,
        // optical and RAM disks only, never a mapped network drive.
        if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6) {
            return false;
        }
        if path.ancestors().skip(1).any(|dir| {
            dir.symlink_metadata().map_or(true, |m| {
                m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            })
        }) {
            return false;
        }
    }
    true
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn local_file(file: &File) -> bool {
    use std::os::fd::AsRawFd;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: this handle remains open and fstatfs writes to the supplied
    // output buffer. The struct is only read after a successful call.
    let stat = unsafe {
        if libc::fstatfs(file.as_raw_fd(), stat.as_mut_ptr()) != 0 {
            return false;
        }
        stat.assume_init()
    };
    #[cfg(target_os = "macos")]
    {
        stat.f_flags & libc::MNT_LOCAL as u32 != 0
    }
    #[cfg(target_os = "linux")]
    {
        // NFS, SMB, CIFS, SMB2 and AFS on the Linux test runner.
        !matches!(
            stat.f_type as u32,
            0x6969 | 0x517B | 0xFF534D42 | 0xFE534D42 | 0x5346414F
        )
    }
}

#[cfg(windows)]
fn local_file(file: &File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_DISK};
    // SAFETY: the borrowed handle is open throughout this non-owning call.
    unsafe { GetFileType(file.as_raw_handle()) == FILE_TYPE_DISK }
}

fn read_object<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, &'static str> {
    if !local_path(path) {
        return Err(LOCAL);
    }
    let meta = path.symlink_metadata().map_err(|_| LOCAL)?;
    if !regular(&meta) || meta.len() > MAX {
        return Err(LOCAL);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(|_| LOCAL)?;
    if !regular(&file.metadata().map_err(|_| LOCAL)?) || !local_file(&file) {
        return Err(LOCAL);
    }
    let mut bytes = Vec::new();
    file.take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| LOCAL)?;
    if bytes.len() as u64 > MAX {
        return Err(LOCAL);
    }
    // serde permits positional arrays for structs. Skin files are objects.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(INVALID);
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_reply_defaults_preserve_muted_profiles_and_new_opt_outs() {
        let mut data = json!(Settings::DEFAULT);
        assert_eq!(data["notifications"]["popupDone"], true);
        data.as_object_mut().unwrap().remove("reply_popup_version");
        data["notifications"]["popupDone"] = json!(false);
        let mut old: Settings = serde_json::from_value(data.clone()).unwrap();
        old.migrate_reply_popup();
        assert!(old.notifications.popup_done);
        old.notifications.popup_done = false;
        let mut saved: Settings = serde_json::from_value(json!(old)).unwrap();
        saved.migrate_reply_popup();
        assert!(!saved.notifications.popup_done);
        for toggle in ["popup", "popupWaiting"] {
            data["notifications"][toggle] = json!(false);
            let mut muted: Settings = serde_json::from_value(data.clone()).unwrap();
            muted.migrate_reply_popup();
            assert!(!muted.notifications.popup_done);
            data["notifications"][toggle] = json!(true);
        }
    }
    const MINT: &str = include_str!("../../examples/otter-mint.json");
    const APRICOT: &str = include_str!("../../examples/otter-apricot.json");

    #[test]
    fn builtins_and_example_packs_are_distinct_and_complete() {
        let mut p = Settings::DEFAULT;
        for (theme, name, expected) in [
            ("classic", "经典", CLASSIC),
            ("ocean", "海洋", OCEAN),
            ("berry", "莓果", BERRY),
        ] {
            p.update(&json!({"op":"petSettings","theme":theme}))
                .unwrap();
            assert_eq!(p.name(), name);
            assert_eq!(p.palette().unwrap(), expected);
        }
        for (bytes, name, fur, badge) in [
            (MINT, "薄荷心", 0x8ED7C4, [54, 127, 62, 28, 8]),
            (APRICOT, "杏子花", 0xEEAE7F, [8, 42, 85, 42, 8]),
        ] {
            p.custom = Some(serde_json::from_str(bytes).unwrap());
            p.theme = Theme::Custom;
            assert_eq!(p.name(), name);
            let palette = p.palette().unwrap();
            assert_eq!(palette.fur, fur);
            assert_eq!(palette.badge, badge);
            let copy: Settings = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
            assert_eq!(copy.palette().unwrap(), palette);
            assert!(copy == p);
        }
    }

    #[test]
    fn malformed_ambiguous_and_executable_fields_never_load() {
        let raw: Value = serde_json::from_str(MINT).unwrap();
        for (key, value) in [
            ("version", json!(2)),
            ("version", json!("1")),
            ("name", json!(" ")),
            ("name", json!("名".repeat(25))),
            ("name", json!("A\u{202e}B")),
            ("laptop", json!("#fF00Ff")),
            ("cream", json!("rrggbb")),
            ("fur", json!("#FFFFFF00")),
            ("accent", json!("#+abcde")),
            ("badge", json!([0, 1, 2, 3])),
            ("badge", json!([128, 1, 2, 3, 4])),
            ("badge", json!([1, 1, 2, 3, -1])),
            ("asset", json!("../icon")),
            ("script", json!("run")),
            ("url", json!("https://example.invalid")),
        ] {
            let mut v = raw.clone();
            v[key] = value;
            assert!(
                serde_json::from_value::<Pack>(v)
                    .ok()
                    .and_then(|p| p.palette().ok())
                    .is_none(),
                "{key}"
            );
        }
        assert!(serde_json::from_str::<Pack>(&MINT.replacen('{', r#"{"version":1,"#, 1)).is_err());
        for v in [
            json!({}),
            json!({"op":"petSettings","theme":"custom"}),
            json!({"op":"petSettings","mode":{"auto":null}}),
            json!({"op":"petSettings","mode":"eco","theme":"ocean"}),
            json!({"op":"petSettings","reset":false}),
            json!({"op":"petSettings","theme":"other"}),
            json!({"op":"petSettings","mode":"other"}),
            json!({"op":"petSettings","importPath":"../pack.json"}),
            json!({"op":"petSettings","unknown":1}),
        ] {
            let mut p = Settings::DEFAULT;
            assert!(p.update(&v).and_then(|_| p.palette()).is_err(), "{v}");
        }
    }
}
