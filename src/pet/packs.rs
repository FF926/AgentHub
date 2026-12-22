//! Read-only discovery of installed pets. Only explicit create/export/import actions write a pack.
//! Never execute a manifest, fetch a referenced URL or overwrite another application's pet.
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

mod atlas;
pub use atlas::{builtin_sheet, decode_sheet};
mod portable;
pub use portable::transfer;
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
    manifest: Option<&'static str>,
}

// Prefer current manifests, even when an older Codex used a different home.
fn codex_roots(custom: Option<PathBuf>, default: Option<PathBuf>) -> Vec<Library> {
    let mut homes = Vec::new();
    for root in custom.into_iter().chain(default) {
        if root.is_absolute() && !homes.contains(&root) {
            homes.push(root);
        }
    }
    let mut libraries = Vec::new();
    for (folder, file) in [("pets", "pet.json"), ("avatars", "avatar.json")] {
        for home in &homes {
            libraries.push(Library {
                source: "Codex",
                root: home.join(folder),
                manifest: Some(file),
            });
        }
    }
    libraries
}

fn codex_libraries() -> Vec<Library> {
    codex_roots(
        env::var_os("CODEX_HOME").map(PathBuf::from),
        env::home_dir().map(|p| p.join(".codex")),
    )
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
    Some(Library {
        source,
        root,
        manifest: (target != "legacy").then_some("pet.json"),
    })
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

// Check each component before descending, including the parent of the library.
// create_dir_all could create subdirectories on the other side of a symlink.
fn directory(path: &Path, create: bool) -> bool {
    if !path.is_absolute() || path.components().any(|p| p == Component::ParentDir) {
        return false;
    }
    path.ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .all(|part| {
            if create && matches!(part.try_exists(), Ok(false)) {
                let _ = fs::create_dir(part);
            }
            ordinary(part).is_some_and(|m| m.is_dir())
        })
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

fn inspect(dir: &Path, lib: &Library) -> Option<(Pack, String)> {
    if !ordinary(dir)?.is_dir() {
        return None;
    }
    let fallback = dir.file_name()?.to_str()?;
    let (name, file, id) = if let Some(manifest) = lib.manifest {
        let data = read(&dir.join(manifest), 128 * 1024)?;
        let meta: Value = serde_json::from_slice(&data).ok()?;
        let obj = meta.as_object()?;
        let text = |key: &str| {
            obj.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let id = text("id").unwrap_or(fallback);
        let name = text("displayName").or_else(|| text("name")).unwrap_or(id);
        let path = match obj.get("spritesheetPath") {
            None | Some(Value::Null) => "",
            Some(v) => v.as_str()?.trim(),
        };
        let file = if path.is_empty() {
            if dir.join("spritesheet.webp").symlink_metadata().is_ok() {
                "spritesheet.webp"
            } else {
                "spritesheet.png"
            }
        } else {
            path.strip_prefix("./")
                .or_else(|| path.strip_prefix(".\\"))
                .unwrap_or(path)
        };
        (name.to_owned(), file.to_owned(), id.to_owned())
    } else {
        (
            fallback.to_owned(),
            "sheet.webp".to_owned(),
            fallback.to_owned(),
        )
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
    Some((
        Pack {
            name,
            path,
            source: lib.source.to_owned(),
        },
        id,
    ))
}

pub fn discover() -> Vec<Pack> {
    let mut libraries = codex_libraries();
    libraries.extend(
        ["agenthub", "agentpet", "legacy"]
            .into_iter()
            .filter_map(library),
    );
    scan(libraries)
}

fn scan(libraries: Vec<Library>) -> Vec<Pack> {
    let mut packs = Vec::new();
    let mut ids = HashSet::new();
    let mut sheets = HashSet::new();
    for lib in libraries {
        if !directory(&lib.root, false) {
            continue;
        }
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
                inspect(&dir, &lib)
            })
            .collect();
        found.sort_by(|(a, _), (b, _)| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
        for (pack, id) in found {
            if ids.contains(&id) {
                continue;
            }
            let Some(bytes) = read(&pack.path, MAX_BYTES) else {
                continue;
            };
            if sheets.insert(Sha256::digest(&bytes)) {
                ids.insert(id);
                packs.push(pack);
            }
        }
    }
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
    save_prepared(lib, name, &data, ext).map(|(pack, _)| pack)
}

fn save_prepared(
    lib: &Library,
    name: &str,
    data: &[u8],
    ext: &str,
) -> Result<(Pack, bool), &'static str> {
    let digest = format!("{:x}", Sha256::digest(data));
    let id = format!("agenthub-{}", &digest[..24]);
    let dir = lib.root.join(&id);
    let file = format!("spritesheet.{ext}");
    let manifest = json!({
        "id":id, "displayName":name, "description":"AgentHub",
        "spritesheetPath":file,
    });
    if !directory(&lib.root, true) {
        return Err(SAVE_ERROR);
    }
    match fs::create_dir(&dir) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let (pack, _) = inspect(&dir, lib).ok_or(SAVE_ERROR)?;
            if read(&pack.path, MAX_BYTES).as_deref() == Some(data) {
                return Ok((pack, false));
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
    if write(path.clone(), data)
        .and_then(|_| write(dir.join("pet.json"), manifest.to_string().as_bytes()))
        .is_err()
    {
        for p in created {
            let _ = fs::remove_file(p);
        }
        let _ = fs::remove_dir(dir);
        return Err(SAVE_ERROR);
    }
    Ok((
        Pack {
            name: name.to_owned(),
            path,
            source: lib.source.to_owned(),
        },
        true,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn scratch() -> Library {
        let root =
            std::env::temp_dir().join(format!("hub-pets-{:016x}", getrandom::u64().unwrap()));
        fs::create_dir(&root).unwrap();
        Library {
            root: root.canonicalize().unwrap(),
            source: "AgentPet",
            manifest: Some("pet.json"),
        }
    }

    #[test]
    fn scan_prefers_current_codex_pets_then_avatars_and_deduplicates_by_id_or_sheet() {
        let tmp = scratch();
        let custom = tmp.root.join("custom");
        let default = tmp.root.join(".codex");
        let libs = codex_roots(Some(custom), Some(default));
        let add = |idx: usize, folder: &str, meta: Value, sheet: &str, data: u8| {
            let root = libs[idx].root.join(folder);
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join(libs[idx].manifest.unwrap()), meta.to_string()).unwrap();
            fs::write(root.join(sheet), [data; 32]).unwrap();
        };
        add(
            0,
            "a",
            json!({"id":"a", "displayName":"千问娘", "name":"unused"}),
            "spritesheet.webp",
            1,
        );
        add(
            1,
            "b",
            json!({"id":"b", "displayName":" ", "name":"Cogo"}),
            "spritesheet.png",
            2,
        );
        add(
            2,
            "c",
            json!({"id":"c", "spritesheetPath":"./c.png"}),
            "c.png",
            3,
        );
        add(3, "d", json!({}), "spritesheet.webp", 4);
        add(3, "duplicate1", json!({"id":"b"}), "spritesheet.webp", 5);
        add(3, "duplicate2", json!({"id":"z"}), "spritesheet.webp", 1);
        let packs = scan(libs);
        assert!(packs.iter().all(|p| p.source == "Codex"));
        assert_eq!(
            packs.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["千问娘", "Cogo", "c", "d"]
        );
        fs::remove_dir_all(tmp.root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refuses_linked_roots_and_files() {
        use std::os::unix::fs::symlink;
        let tmp = scratch();
        let linked = tmp.root.join("linked");
        symlink(&tmp.root, &linked).unwrap();
        assert!(!directory(&linked.join("pets"), true));
        assert!(!tmp.root.join("pets").exists());
        fs::write(tmp.root.join("pet.json"), b"{}").unwrap();
        fs::write(tmp.root.join("real.webp"), [42; 32]).unwrap();
        symlink(
            tmp.root.join("real.webp"),
            tmp.root.join("spritesheet.webp"),
        )
        .unwrap();
        assert!(inspect(&tmp.root, &tmp).is_none());
        fs::remove_dir_all(tmp.root).unwrap();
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
            assert!(inspect(dir, &lib).is_none());
        }
        fs::write(
            &json_path,
            json!({"displayName":"测试","spritesheetPath":"sheet.png"}).to_string(),
        )
        .unwrap();
        assert_eq!(inspect(dir, &lib).unwrap().0.name, "测试");
        fs::write(&json_path, vec![b' '; 128 * 1024 + 1]).unwrap();
        assert!(inspect(dir, &lib).is_none());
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
        assert_eq!(inspect(dir, &lib).unwrap().0, first);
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
