//! Compare the DB directory with a live ZCode workspace reference. A directory
//! is an extra check, never a substitute for host, session and workspace IDs.
//! No filesystem access (including mapped drives or network shares) is needed.

pub(crate) fn same_workspace(a: &str, b: &str) -> bool {
    equivalent(a, b, cfg!(windows))
}

fn equivalent(a: &str, b: &str, windows: bool) -> bool {
    let normalize = |raw: &str| {
        if raw.is_empty() || raw.len() > 4096 || raw.chars().any(char::is_control) {
            return None;
        }
        if windows {
            disk_path(raw)
        } else {
            // A slash is the only Unix separator. Don't change case, Unicode
            // normalization, or literal backslashes on case-sensitive volumes.
            if !raw.starts_with('/') || raw.starts_with("//") {
                return None;
            }
            let mut path = String::from("/");
            path.push_str(parts(&raw[1..], false)?);
            Some(path)
        }
    };
    matches!((normalize(a), normalize(b)), (Some(x), Some(y)) if x == y)
}

fn parts(mut s: &str, windows: bool) -> Option<&str> {
    if s.is_empty() {
        return Some(s);
    }
    s = s.strip_suffix('/').unwrap_or(s);
    if s.split('/').any(|item| {
        matches!(item, "" | "." | "..")
            || (windows
                && (item.ends_with([' ', '.'])
                    || item.contains([':', '*', '?', '"', '<', '>', '|'])))
    }) {
        return None;
    }
    Some(s)
}

fn disk_path(raw: &str) -> Option<String> {
    // Win32 verbatim disk paths have literal semantics. Only standard drive
    // paths composed of ordinary names can match their non-verbatim aliases.
    let raw = match raw.strip_prefix(r"\\?\") {
        Some(v) if v.contains('/') || v.starts_with('\\') => return None,
        Some(v) => v,
        None => raw,
    };
    let path = raw.replace('\\', "/");
    if let Some(unc) = path.strip_prefix("//") {
        let name = parts(unc, true)?;
        if !name.contains('/') {
            return None;
        }
        return Some(format!("//{name}"));
    }
    let [drive, b':', b'/', ..] = path.as_bytes() else {
        return None;
    };
    if !drive.is_ascii_alphabetic() {
        return None;
    }
    Some(format!(
        "{}:/{}",
        drive.to_ascii_uppercase() as char,
        parts(&path[3..], true)?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_windows_separator_drive_and_root_variants_only() {
        let p = r"d:\项目.v2\Comfy UI";
        for alias in ["D:/项目.v2/Comfy UI/", r"\\?\D:\项目.v2\Comfy UI", p] {
            assert!(equivalent(p, alias, true));
        }
        assert!(equivalent("c:/", r"\\?\C:\", true));
        assert!(equivalent(
            r"\\host\share\.folder",
            "//host/share/.folder/",
            true
        ));
        for other in [
            "D:/项目.v2/Comfy ui",
            "D:/项目.v2",
            "E:/项目.v2/Comfy UI",
            "D:/项目.v2//Comfy UI",
            "D:/项目.v2/Comfy UI.",
            "D:/项目.v2/Comfy UI ",
        ] {
            assert!(!equivalent(p, other, true));
        }
        for bad in [
            "D:relative",
            "",
            "D:/a/./b",
            "D:/a/../b",
            "D://",
            "C:/part:stream",
            r"\\.\PIPE\foo",
            r"\\?\GLOBALROOT\Device",
            r"\\?\\\host\share",
            r"\\?\D:/file",
            "D:/ab\0c",
        ] {
            assert!(!equivalent(bad, bad, true));
        }
    }

    #[test]
    fn conservative_posix_identity() {
        assert!(equivalent("/work/app/.git/", "/work/app/.git", false));
        assert!(equivalent("/", "/", false));
        for path in [
            "",
            "project",
            "/project/..",
            "/project/.",
            "/project//",
            "//",
            ".",
        ] {
            assert!(!equivalent(path, path, false));
        }
        assert!(!equivalent("/Project", "/project", false));
        assert!(!equivalent("/one/two", r"/one\two", false));
    }
}
