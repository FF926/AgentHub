//! Parse only the two target types understood by both desktop clients.
//! No filesystem lookups, protocol handlers, or network requests at parse time.
use percent_encoding::percent_decode_str;
use url::Url;

const MAX_TARGET_BYTES: usize = 4096;

fn clean(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_TARGET_BYTES
        && s.trim() == s
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' |
                           '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{fffd}')
        })
        && !crate::observe::sensitive(s)
}

fn web(s: &str) -> Option<String> {
    let (scheme, rest) = s.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || !clean(s)
        || s.contains(['\\', '"', '<', '>'])
        || s.chars().any(char::is_whitespace)
    {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(['@', '%']) {
        return None;
    }
    let decoded = percent_decode_str(s).decode_utf8().ok()?;
    if !clean(&decoded) {
        return None;
    }
    let url = Url::parse(s).ok()?;
    (url.has_host() && url.username().is_empty() && url.password().is_none() && clean(url.as_str()))
        .then(|| url.into())
}

fn drive(s: &str) -> bool {
    matches!(
        s.as_bytes(),
        [b'a'..=b'z' | b'A'..=b'Z', b':', b'/' | b'\\', ..]
    )
}

fn valid_part(s: &str, windows: bool) -> bool {
    if s.is_empty()
        || matches!(s, "." | "..")
        || s.contains([':', '/', '\\', '?', '*', '"', '<', '>', '|'])
    {
        return false;
    }
    if !windows {
        return true;
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !s.ends_with([' ', '.'])
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|n| {
                n.chars().count() == 1
                    && n.starts_with([
                        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
                    ])
            })
        })
}

fn absolute(s: &str, windows: bool) -> bool {
    let rest = if windows && drive(s) {
        &s[3..]
    } else if !windows && s.starts_with('/') {
        &s[1..]
    } else {
        return false;
    };
    clean(s)
        && rest
            .split(if windows { '\\' } else { '/' })
            .all(|p| valid_part(p, windows))
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

// Codex references often include GitHub line ranges or editor line:column.
// Only the containing file can be selected in the native file manager.
fn strip_location(mut path: &str) -> &str {
    if let Some((file, line)) = path.rsplit_once("#L") {
        if line
            .split_once("-L")
            .map_or_else(|| digits(line), |(a, b)| digits(a) && digits(b))
        {
            return file;
        }
    }
    for _ in 0..2 {
        if let Some((file, _)) = path.rsplit_once(':').filter(|(_, n)| digits(n)) {
            if !file.contains(['/', '\\', '.']) {
                break;
            }
            path = file;
        } else {
            break;
        }
    }
    path
}

fn local(raw: &str, cwd: &str, windows: bool) -> Option<String> {
    if !clean(raw) {
        return None;
    }
    let uri = raw
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("file://"));
    let raw = if uri { &raw[7..] } else { raw };
    if uri && !raw.starts_with('/') {
        return None;
    }
    let decoded = percent_decode_str(strip_location(raw)).decode_utf8().ok()?;
    if !clean(&decoded) || decoded.starts_with(['\\', '~', '#']) || decoded.starts_with("//") {
        return None;
    }
    let mut path = decoded.as_ref();
    if windows && path.starts_with('/') && drive(&path[1..]) {
        path = &path[1..];
    }
    let separator = if windows { "\\" } else { "/" };
    let path = path.replace('/', separator);
    if absolute(&path, windows) {
        return Some(path);
    }
    if uri || path.starts_with(['\\', '/']) || drive(&path) {
        return None;
    }
    let cwd = cwd.replace('/', separator);
    let base = cwd.trim_end_matches(separator);
    let name = path
        .strip_prefix(if windows { ".\\" } else { "./" })
        .unwrap_or(&path);
    if cwd.is_empty()
        || cwd.starts_with("//")
        || (windows && !drive(&cwd))
        || !name.split(separator).all(|p| valid_part(p, windows))
    {
        return None;
    }
    let joined = format!("{base}{separator}{name}");
    absolute(&joined, windows).then_some(joined)
}

/// CommonMark autolinks cover angle brackets. In ordinary prose also recognize
/// standalone HTTP(S) URLs, leaving Chinese punctuation and enclosing pairs out.
pub(super) fn bare_urls(s: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut consumed = 0;
    s.match_indices(['h', 'H']).filter_map(move |(start, _)| {
        let tail = &s[start..];
        if start < consumed
            || !(tail
                .get(..8)
                .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
                || tail
                    .get(..7)
                    .is_some_and(|p| p.eq_ignore_ascii_case("http://")))
            || s[..start].chars().next_back().is_some_and(|c| {
                !c.is_whitespace() && !"([{<\"'（【《“‘：，。、；！？」".contains(c)
            })
        {
            return None;
        }
        let mut depth = 0usize;
        let mut square = 0usize;
        let stop = tail
            .find(|c: char| {
                if c.is_whitespace() || "<>\"'‘’“”【】《》。，、；：？！…（）「」".contains(c)
                {
                    return true;
                }
                match c {
                    '(' => depth += 1,
                    '[' => square += 1,
                    ')' if depth > 0 => depth -= 1,
                    ']' if square > 0 => square -= 1,
                    ')' | ']' | '}' => return true,
                    _ => {}
                }
                false
            })
            .unwrap_or(tail.len());
        consumed = start + stop;
        let url = tail[..stop].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        Some((start, start + url.len()))
    })
}

pub(super) fn resolve(raw: &str, cwd: &str) -> Option<(&'static str, String)> {
    if raw.contains("://")
        && !raw
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("file://"))
    {
        web(raw).map(|s| ("web", s))
    } else {
        local(raw, cwd, cfg!(windows)).map(|s| ("file", s))
    }
}

/// Recheck the native action at click time. No relative paths or URI conversion here.
pub fn valid_chat_target(kind: &str, target: &str) -> bool {
    match kind {
        "web" => web(target).is_some(),
        "file" => absolute(target, cfg!(windows)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_links_use_explicit_origins_and_safe_normalization() {
        assert_eq!(
            web("HTTPS://EXAMPLE.org:443/首页?x=1&y=2#top").unwrap(),
            "https://example.org/%E9%A6%96%E9%A1%B5?x=1&y=2#top"
        );
        for ok in [
            "http://localhost:3000",
            "http://[::1]:8000/",
            "https://example.org/a%20b",
            "https://例子.测试/",
        ] {
            assert!(valid_chat_target("web", ok), "{ok}");
            assert!(!valid_chat_target("file", ok));
        }
        for bad in [
            "https://",
            "https:///host/path",
            "https://@example.org",
            "http://name:p@example.org",
            "https://example.org:invalid",
            "https://example.org/%00",
            "https://ex.org/%0D%0AHost:xx",
            "https://ex.org/?to%6ben=123",
            "https://ex.org/%E2%80%AE",
            "https://ex.org/a\u{2066}b",
            "https://ex.org/a b",
            "https://example.org\\@other.org",
            "https://example.org/\"",
            "cmd://foo",
            "file:///etc/passwd",
            "http:example.org",
            "//example.org",
        ] {
            assert!(!valid_chat_target("web", bad), "{bad}");
        }
        assert!(!valid_chat_target("file", "D:/a/../b"));
        assert!(!valid_chat_target("app", "https://example.org"));
    }

    #[test]
    fn local_links_use_the_session_directory_and_strip_only_source_locations() {
        for (path, want) in [
            ("file:///D:/Data/a%20b.md#L24", r"D:\Data\a b.md"),
            ("/D:/Data/结果.md:12:9", r"D:\Data\结果.md"),
            ("D:/Data/结果.md#L11-L40", r"D:\Data\结果.md"),
            (r"D:\Data\结果.md", r"D:\Data\结果.md"),
            ("./src/lib.rs#L10", r"D:\App\src\lib.rs"),
        ] {
            assert_eq!(local(path, "D:/App", true).as_deref(), Some(want), "{path}");
        }
        for (path, want) in [
            (
                "file:///Users/me/文档%20目录/a.md",
                "/Users/me/文档 目录/a.md",
            ),
            ("/tmp/报告%23一.md#L3", "/tmp/报告#一.md"),
            ("湖区变化.md", "/work/湖区变化.md"),
            ("src/main.rs:1:2", "/work/src/main.rs"),
        ] {
            assert_eq!(local(path, "/work", false).as_deref(), Some(want), "{path}");
        }
        for (cwd, win) in [("/work", false), ("D:/work", true)] {
            for bad in [
                "../outside",
                "%2e%2e/outside",
                "./../../outside",
                "file://server/dir",
                "//drive/share",
                r"\\server\file",
                "file:////server/dir",
                "data:value",
                "javascript:alert(1)",
                "mailto:a@x.org",
                "x%00y",
                "#fragment",
                "foo%0a.md",
                "https%3a//example.org",
                "a/./b",
            ] {
                assert!(local(bad, cwd, win).is_none(), "{bad}");
            }
            assert!(local("README.md", "", win).is_none());
        }
        for bad in [
            r"C:foo",
            r"C:\NUL.txt",
            "C:/tmp/COM1.log",
            "C:/tmp/lpt¹",
            r"\\?\C:\file",
            r"\\.\pipe\shell",
            "C:/tmp/a:exec",
            "C:/tmp/... /x",
            "C:/tmp/%5c%5cserver",
            "file:///tmp/external",
            "D:/app/a.",
        ] {
            assert!(local(bad, "D:/work", true).is_none(), "{bad}");
        }
    }
}
