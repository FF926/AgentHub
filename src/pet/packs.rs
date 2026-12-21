//! Read-only discovery of installed pets. Only explicit create/export actions write a pack.
//! Never execute a manifest, fetch a referenced URL or overwrite another application's pet.
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

mod atlas;
pub use atlas::{builtin_sheet, decode_sheet};
#[cfg(target_os = "macos")]
mod native;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const SAVE_ERROR: &str = "无法保存宠物包，请检查目录权限。";

#[derive(Debug, Clone, Serialize, Eq, PartialEq)]
pub struct Pack {
    pub name: String,
    pub path: PathBuf,
    pub source: String,
}

struct Library {
    source: &'static str,
    root: PathBuf,
}

fn library(target: &str) -> Option<Library> {
    let home = env::home_dir().filter(|p| p.is_absolute())?;
    let (source, root) = match target {
        "agenthub" => ("AgentHub", home.join(".agenthub/pets")),
        "agentpet" => ("AgentPet", home.join(".agentpet/pets")),
        "codex" => {
            let root = match env::var_os("CODEX_HOME").filter(|s| !s.is_empty()) {
                Some(dir) => PathBuf::from(dir),
                None => home.join(".codex"),
            };
            if !root.is_absolute() {
                return None;
            }
            ("Codex", root.join("pets"))
        }
        #[cfg(target_os = "macos")]
        "legacy" => (
            "AgentHub",
            home.join("Library/Application Support/AgentHub/Skins"),
        ),
        _ => return None,
    };
    Some(Library { source, root })
}

fn ordinary(path: &Path) -> Option<fs::Metadata> {
    let meta = path.symlink_metadata().ok()?;
    if meta.is_symlink() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return None;
        } // reparse point
    }
    Some(meta)
}

fn read(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let meta = ordinary(path)?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return None;
    }
    let mut buf = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(limit as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() <= limit).then_some(buf)
}

fn valid_name(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 80 && !s.chars().any(char::is_control)
}

fn inspect(dir: &Path, source: &str, legacy: bool) -> Option<Pack> {
    if !ordinary(dir)?.is_dir() {
        return None;
    }
    let fallback = dir.file_name()?.to_str()?;
    let (name, file) = if legacy {
        (fallback.to_owned(), "sheet.webp".to_owned())
    } else {
        let data = read(&dir.join("pet.json"), 128 * 1024)?;
        let meta: Value = serde_json::from_slice(&data).ok()?;
        let obj = meta.as_object()?;
        let name = obj
            .get("displayName")
            .or_else(|| obj.get("name"))
            .and_then(Value::as_str)
            .unwrap_or(fallback);
        let file = match obj.get("spritesheetPath") {
            Some(v) => v.as_str()?,
            None => "spritesheet.webp",
        };
        (name.trim().to_owned(), file.to_owned())
    };
    if !valid_name(&name)
        || file.starts_with('.')
        || file.contains(['/', '\\', ':'])
        || file.chars().any(char::is_control)
        || !matches!(
            Path::new(&file)
                .extension()?
                .to_str()?
                .to_ascii_lowercase()
                .as_str(),
            "webp" | "png"
        )
    {
        return None;
    }
    let path = dir.join(file);
    let info = ordinary(&path)?;
    if !info.is_file() || !(16..=MAX_BYTES as u64).contains(&info.len()) {
        return None;
    }
    Some(Pack {
        name,
        path,
        source: source.to_owned(),
    })
}

pub fn discover() -> Vec<Pack> {
    let mut packs = Vec::new();
    for key in ["agenthub", "agentpet", "codex", "legacy"] {
        let Some(lib) = library(key) else { continue };
        let Ok(dirs) = fs::read_dir(&lib.root) else {
            continue;
        };
        let mut found: Vec<_> = dirs
            .flatten()
            .take(2048)
            .filter_map(|entry| {
                let dir = entry.path();
                if entry.file_name().to_string_lossy().starts_with('.') {
                    return None;
                }
                inspect(&dir, lib.source, key == "legacy")
            })
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
        packs.extend(found);
    }
    // A pack exported to both apps retains its content-derived directory name.
    let mut ids = std::collections::HashSet::new();
    packs.retain(|p| {
        let id = p
            .path
            .parent()
            .and_then(Path::file_name)
            .and_then(|x| x.to_str())
            .unwrap_or("");
        !id.starts_with("agenthub-")
            || !id[9..].bytes().all(|b| b.is_ascii_hexdigit())
            || id.len() != 33
            || ids.insert(id.to_owned())
    });
    packs
}

pub fn create(name: &str, bytes: &[u8]) -> Result<Pack, &'static str> {
    export(name, bytes, "agenthub")
}

pub fn export(name: &str, bytes: &[u8], target: &str) -> Result<Pack, &'static str> {
    if !matches!(target, "agenthub" | "agentpet" | "codex") {
        return Err("不支持的宠物目录。");
    }
    let lib = library(target).ok_or("找不到宠物目录，请检查主目录设置。")?;
    save(&lib, name, bytes)
}

fn save(lib: &Library, name: &str, bytes: &[u8]) -> Result<Pack, &'static str> {
    let name = name.trim();
    if !valid_name(name) {
        return Err("请输入 1 至 80 个字符的宠物名称。");
    }
    let (data, ext) = atlas::prepare(bytes, lib.source == "Codex")?;
    let digest = format!("{:x}", Sha256::digest(&data));
    let id = format!("agenthub-{}", &digest[..24]);
    let dir = lib.root.join(&id);
    let file = format!("spritesheet.{ext}");
    let manifest = json!({
        "id":id, "displayName":name, "description":"AgentHub",
        "spritesheetPath":file,
    });
    fs::create_dir_all(&lib.root).map_err(|_| SAVE_ERROR)?;
    if !ordinary(&lib.root).is_some_and(|m| m.is_dir()) {
        return Err(SAVE_ERROR);
    }
    match fs::create_dir(&dir) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let pack = inspect(&dir, lib.source, false).ok_or(SAVE_ERROR)?;
            if read(&pack.path, MAX_BYTES).as_deref() == Some(data.as_ref()) {
                return Ok(pack);
            }
            return Err("已有同名目录，未覆盖原有文件。");
        }
        Err(_) => return Err(SAVE_ERROR),
        Ok(()) => {}
    }
    // Write the manifest last. Only remove the files that this call created if a write fails.
    let mut created = Vec::new();
    let mut write = |path: PathBuf, buf: &[u8]| -> io::Result<()> {
        let mut f = fs::File::create_new(&path)?;
        created.push(path);
        f.write_all(buf)?;
        f.sync_all()
    };
    let path = dir.join(file);
    if write(path.clone(), &data)
        .and_then(|_| write(dir.join("pet.json"), manifest.to_string().as_bytes()))
        .is_err()
    {
        for p in created {
            let _ = fs::remove_file(p);
        }
        let _ = fs::remove_dir(dir);
        return Err(SAVE_ERROR);
    }
    Ok(Pack {
        name: name.to_owned(),
        path,
        source: lib.source.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> Library {
        let root =
            std::env::temp_dir().join(format!("hub-pets-{:016x}", getrandom::u64().unwrap()));
        fs::create_dir(&root).unwrap();
        Library {
            root,
            source: "AgentPet",
        }
    }

    #[test]
    fn only_read_local_files_and_keep_paths_inside_the_pack() {
        let lib = scratch();
        let dir = &lib.root;
        let json_path = dir.join("pet.json");
        fs::write(dir.join("sheet.png"), [1; 32]).unwrap();
        for name in [
            "../sheet.png",
            "a/b.png",
            "C:\\sheet.png",
            "x:sheet.png",
            ".hidden.png",
            "/sheet.png",
            "bad.exe",
        ] {
            fs::write(
                &json_path,
                json!({"displayName":"A","spritesheetPath":name}).to_string(),
            )
            .unwrap();
            assert!(inspect(dir, lib.source, false).is_none());
        }
        fs::write(
            &json_path,
            json!({"displayName":"测试","spritesheetPath":"sheet.png"}).to_string(),
        )
        .unwrap();
        assert_eq!(inspect(dir, lib.source, false).unwrap().name, "测试");
        fs::write(&json_path, vec![b' '; 128 * 1024 + 1]).unwrap();
        assert!(inspect(dir, lib.source, false).is_none());
        assert!(export("Test", &[], "unknown").is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn export_roundtrip_never_overwrites_modified_packs() {
        let lib = scratch();
        let sheet = builtin_sheet();
        assert!(save(&lib, "\n", &sheet).is_err());
        let first = save(&lib, "桌宠", &sheet).unwrap();
        let dir = first.path.parent().unwrap();
        assert_eq!(inspect(dir, lib.source, false).unwrap(), first);
        assert_eq!(save(&lib, "Again", &sheet).unwrap(), first);
        let manifest: Value =
            serde_json::from_slice(&fs::read(dir.join("pet.json")).unwrap()).unwrap();
        assert_eq!(manifest["id"], dir.file_name().unwrap().to_str().unwrap());
        assert_eq!(manifest["spritesheetPath"], "spritesheet.png");
        fs::write(&first.path, [1; 32]).unwrap();
        assert!(save(&lib, "Again", &sheet).is_err());
        assert_eq!(fs::read(&first.path).unwrap(), vec![1; 32]);
        fs::remove_dir_all(&lib.root).unwrap();
    }
}
