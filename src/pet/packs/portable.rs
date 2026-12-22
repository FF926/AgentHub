//! v1: magic/version, count, then (UTF-8 byte count, image byte count,
//! display name, original image) per pet. All integers are little-endian u32.
//! No paths, manifests, settings or user/account identifiers cross devices.
use super::{
    atlas, codex_libraries, directory, library, read, save_prepared, scan, valid_name, Library,
    Pack, MAX_BYTES,
};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const MAGIC: &[u8] = b"AH-PETS\x01";
const LIMIT: usize = 128 * 1024 * 1024;
const MAX_PETS: usize = 128;
const INVALID: &str = "角色包格式无效、已损坏或版本不受支持。";
const OVERSIZE: &str = "角色包最多包含 128 个角色，文件最大 128 MiB。";

/// Only export local Codex characters. Import into AgentHub without changing
/// the active pet or writing into the other application's storage.
pub fn transfer(path: &Path, importing: bool) -> Result<usize, &'static str> {
    if !path.parent().is_some_and(|p| directory(p, false))
        || !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("agenthubpets"))
        || path
            .file_name()
            .is_none_or(|f| f.to_string_lossy().contains(':'))
    {
        return Err("请选择本地 .agenthubpets 文件，路径不能包含链接。");
    }
    if importing {
        let lib = library("agenthub").ok_or("找不到 AgentHub 宠物目录。")?;
        let bytes = read(path, LIMIT).ok_or("无法读取角色包，请选择不超过 128 MiB 的普通文件。")?;
        import(&bytes, &lib)
    } else {
        export(path, &scan(codex_libraries()))
    }
}

fn export(path: &Path, packs: &[Pack]) -> Result<usize, &'static str> {
    if packs.is_empty() {
        return Err("没有找到本机 Codex 角色，请在已安装角色的设备上打包。");
    }
    if packs.len() > MAX_PETS {
        return Err(OVERSIZE);
    }
    let mut out = MAGIC.to_vec();
    out.extend((packs.len() as u32).to_le_bytes());
    for pack in packs {
        let sheet =
            read(&pack.path, MAX_BYTES).ok_or("角色图集已移动或无法读取，请刷新后重试。")?;
        if out.len() + 8 + pack.name.len() + sheet.len() > LIMIT {
            return Err(OVERSIZE);
        }
        atlas::prepare(&sheet, false)?;
        out.extend((pack.name.len() as u32).to_le_bytes());
        out.extend((sheet.len() as u32).to_le_bytes());
        out.extend_from_slice(pack.name.as_bytes());
        out.extend_from_slice(&sheet);
    }
    let mut file =
        fs::File::create_new(path).map_err(|_| "无法创建角色包，请检查权限并使用新文件名。")?;
    if file.write_all(&out).and_then(|_| file.sync_all()).is_err() {
        drop(file);
        let _ = fs::remove_file(path);
        return Err("写入角色包失败，请检查磁盘空间。");
    }
    Ok(packs.len())
}

fn length(bytes: &mut &[u8], max: usize) -> Result<usize, &'static str> {
    let mut raw = [0; 4];
    bytes.read_exact(&mut raw).map_err(|_| INVALID)?;
    let n = u32::from_le_bytes(raw) as usize;
    (1..=max).contains(&n).then_some(n).ok_or(INVALID)
}

fn import(bytes: &[u8], lib: &Library) -> Result<usize, &'static str> {
    let mut rest = bytes.strip_prefix(MAGIC).ok_or(INVALID)?;
    let count = length(&mut rest, MAX_PETS)?;
    let mut pets = Vec::with_capacity(count);
    // Validate *all* entries before creating anything. Decode only one sheet
    // at a time and keep borrowed slices into the bounded input.
    for _ in 0..count {
        let n = length(&mut rest, 80 * 4)?;
        let m = length(&mut rest, MAX_BYTES)?;
        let name = std::str::from_utf8(rest.split_off(..n).ok_or(INVALID)?).map_err(|_| INVALID)?;
        if !valid_name(name) {
            return Err(INVALID);
        }
        let data = rest.split_off(..m).ok_or(INVALID)?;
        let (_, ext) = atlas::prepare(data, false)?;
        pets.push((name.trim(), data, ext));
    }
    if !rest.is_empty() {
        return Err(INVALID);
    }
    let mut added = 0;
    for (name, data, ext) in pets {
        let (_, created) = save_prepared(lib, name, data, ext)?;
        added += usize::from(created);
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pet::packs::{builtin_sheet, tests::scratch};

    #[test]
    fn transfer_preserves_atlas_and_rejects_invalid_packages_before_saving() {
        let tmp = scratch();
        let target = Library {
            source: "AgentHub",
            root: tmp.root.join("imported"),
            manifest: Some("pet.json"),
        };
        let path = tmp.root.join("codex.agenthubpets");
        let pack = Pack {
            name: "千问娘".into(),
            path: tmp.root.join("personal-name.png"),
            source: "Codex".into(),
        };
        let sheet = builtin_sheet();
        fs::write(&pack.path, &sheet).unwrap();
        let entries = std::slice::from_ref(&pack);
        assert_eq!(export(&path, entries), Ok(1));
        assert!(export(&path, entries).is_err());
        let bytes = fs::read(&path).unwrap();
        let offset = MAGIC.len() + 12 + pack.name.len();
        assert_eq!(&bytes[offset..], sheet);
        for end in [0, 7, offset - 1, bytes.len() - 1] {
            assert!(import(&bytes[..end], &target).is_err());
        }
        for pos in [7, 8, 15, 19, 20, offset] {
            let mut bad = bytes.clone();
            bad[pos] = 255;
            assert!(import(&bad, &target).is_err());
        }
        let mut bad = bytes.clone();
        bad[8] = 2;
        bad.extend_from_slice(&bytes[MAGIC.len() + 4..]);
        bad[bytes.len() + 8 + pack.name.len()] = 0;
        assert!(import(&bad, &target).is_err());
        assert!(import(&[bytes.as_slice(), &[0]].concat(), &target).is_err());
        assert!(!target.root.exists());
        assert_eq!(import(&bytes, &target), Ok(1));
        assert_eq!(import(&bytes, &target), Ok(0));
        let installed = scan(vec![target]);
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].name, pack.name);
        assert_eq!(fs::read(&installed[0].path).unwrap(), sheet);
        fs::remove_dir_all(tmp.root).unwrap();
    }
}
