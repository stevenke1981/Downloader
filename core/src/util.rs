use std::path::{Path, PathBuf};

mod disposition;
pub use disposition::{header_text, name_from_disposition};

pub fn human_size(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

pub fn human_eta(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 99 {
        "∞".into()
    } else if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Parse "500K", "2M", "1.5MB", "1TiB", "1048576" into bytes (binary units). `None` when it is
/// not a number, is negative or does not fit in 64 bits.
pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().to_ascii_uppercase();
    let s = s
        .trim_end_matches("/S")
        .trim_end_matches('B')
        .trim_end_matches('I');
    if s.is_empty() {
        return Some(0);
    }
    let (num, shift) = match s.chars().last()? {
        'K' => (&s[..s.len() - 1], 10),
        'M' => (&s[..s.len() - 1], 20),
        'G' => (&s[..s.len() - 1], 30),
        'T' => (&s[..s.len() - 1], 40),
        _ => (s, 0),
    };
    let num = num.trim();
    // Plain digits with an optional fraction are exact; a 64-bit count must not go through f64.
    let plain = num.strip_prefix('+').unwrap_or(num);
    let (whole, frac) = plain.split_once('.').unwrap_or((plain, ""));
    if !whole.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit())
    {
        let bytes = whole.parse::<u128>().ok()?.checked_mul(1 << shift)?;
        let part = if frac.is_empty() {
            0
        } else {
            (format!("0.{frac}").parse::<f64>().ok()? * (1u64 << shift) as f64) as u128
        };
        return u64::try_from(bytes.checked_add(part)?).ok();
    }
    let v: f64 = num.parse().ok()?;
    let bytes = v * (1u64 << shift) as f64;
    // 2^64 as f64: anything at or above it (or not a finite, non-negative number) is rejected.
    (v.is_finite() && v >= 0.0 && bytes < 18_446_744_073_709_551_616.0).then_some(bytes as u64)
}

/// File name from a URL path (percent-decoded), or "download".
pub fn name_from_url(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let path = path.split_once("://").map(|(_, r)| r).unwrap_or(path);
    let last = path
        .split_once('/')
        .map(|(_, p)| p)
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("");
    let dec = percent_encoding::percent_decode_str(last)
        .decode_utf8_lossy()
        .to_string();
    let clean = sanitize(&dec);
    if clean.is_empty() {
        "download".into()
    } else {
        clean
    }
}

/// Windows device names; they are unusable as file stems in any case and with any extension.
const WIN_RESERVED: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
const MAX_NAME_BYTES: usize = 200;

/// COM0-COM9 and LPT0-LPT9, also with the superscript digits Windows treats as digits.
fn is_numbered_device(stem: &str) -> bool {
    let mut chars = stem.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    matches!(prefix.as_str(), "COM" | "LPT")
        && matches!(
            chars.next(),
            Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}')
        )
        && chars.next().is_none()
}

/// Dots and white space are not allowed at either end of a Windows name.
fn is_edge(c: char) -> bool {
    c == '.' || c.is_whitespace()
}

/// A single path component that is valid on Windows and unchanged when sanitised again.
pub fn sanitize(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut n = n.trim_matches(is_edge).to_string();
    let stem = n
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if WIN_RESERVED.contains(&stem.as_str()) || is_numbered_device(&stem) {
        n.insert(0, '_');
    }
    truncate_name(&n, MAX_NAME_BYTES)
}

/// Shorten `n` to at most `max` UTF-8 bytes: cut the stem on a char boundary and keep
/// the extension when it is at most 16 bytes long.
fn truncate_name(n: &str, max: usize) -> String {
    if n.len() <= max {
        return n.to_string();
    }
    let (stem, ext) = match n.rfind('.') {
        Some(i) if i > 0 && n.len() - i - 1 <= 16 => (&n[..i], &n[i..]),
        _ => (n, ""),
    };
    let mut end = (max - ext.len()).min(stem.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ext}", stem[..end].trim_end_matches(is_edge))
}

/// `dir/name`, or `dir/name (1).ext` ... if that (or its .part) already exists. Candidates
/// stay within the name length limit: a long stem is shortened to make room for the counter.
pub fn unique_name(dir: &Path, name: &str) -> String {
    let taken = |n: &str| dir.join(n).exists() || dir.join(format!("{n}.part")).exists();
    if !taken(name) {
        return name.to_string();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && e.len() <= 16 => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    let candidate = |i: u32| {
        let suffix = format!(" ({i})");
        let mut end = MAX_NAME_BYTES
            .saturating_sub(suffix.len() + ext.len())
            .min(stem.len());
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}{suffix}{ext}", stem[..end].trim_end_matches(is_edge))
    };
    (1..).map(candidate).find(|n| !taken(n)).unwrap()
}

/// Free bytes available to the current user on the volume holding `dir` (or its nearest existing
/// parent). `None` when it cannot be determined, so the caller skips the precheck.
pub fn free_space(dir: &Path) -> Option<u64> {
    let existing = dir.ancestors().find(|p| p.exists())?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDiskFreeSpaceExW(
                directory: *const u16,
                available: *mut u64,
                total: *mut u64,
                free: *mut u64,
            ) -> i32;
        }
        let wide: Vec<u16> = existing.as_os_str().encode_wide().chain([0]).collect();
        let mut available = 0u64;
        let (mut total, mut free) = (0u64, 0u64);
        // SAFETY: `wide` is NUL-terminated and the out pointers are valid for the call.
        let ok =
            unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) };
        (ok != 0).then_some(available)
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(existing.as_os_str().as_bytes()).ok()?;
        // SAFETY: an all-zero `statvfs` is a valid value for this plain C struct.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `path` is NUL-terminated and `st` is valid for writes for the call.
        if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 {
            return None;
        }
        // Field widths differ between systems (u32 on macOS, u64 on 64-bit Linux).
        #[allow(clippy::useless_conversion)]
        let (blocks, avail, frsize) = (
            u64::from(st.f_blocks),
            u64::from(st.f_bavail),
            u64::from(st.f_frsize),
        );
        // Some virtual or network file systems report no size at all: don't block on those.
        if blocks == 0 || frsize == 0 {
            return None;
        }
        avail.checked_mul(frsize)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = existing;
        None
    }
}

/// Name to save `name` under in `dir` according to `p`.
pub fn resolve_conflict(
    dir: &Path,
    name: &str,
    p: crate::task::ConflictPolicy,
) -> Result<String, String> {
    use crate::task::ConflictPolicy;
    match p {
        ConflictPolicy::Rename => Ok(unique_name(dir, name)),
        ConflictPolicy::Overwrite => Ok(name.to_string()),
        ConflictPolicy::Skip => {
            let path = dir.join(name);
            if path.exists() {
                Err(format!("file exists: {}", path.display()))
            } else {
                Ok(name.to_string())
            }
        }
    }
}

/// First "http 404", "status 503", "status code 500", "server returned 403" status in `s`.
fn http_status(s: &str) -> Option<u16> {
    ["http ", "status ", "status code ", "server returned "]
        .iter()
        .find_map(|p| {
            s.match_indices(p).find_map(|(i, _)| {
                let rest = &s.as_bytes()[i + p.len()..];
                (rest.len() >= 3
                    && rest[..3].iter().all(u8::is_ascii_digit)
                    && (b'1'..=b'5').contains(&rest[0])
                    && rest.get(3).is_none_or(|b| !b.is_ascii_digit()))
                .then(|| s[i + p.len()..i + p.len() + 3].parse().ok())
                .flatten()
            })
        })
}

/// Stable machine-readable class of an error message:
/// http | network | verify | conflict | duplicate | disk | module | auth | invalid | error.
pub fn error_code(msg: &str) -> &'static str {
    let m = msg.trim().to_ascii_lowercase();
    if m.starts_with("duplicate:") {
        "duplicate"
    } else if m.starts_with("file exists:") {
        "conflict"
    } else if m.starts_with("not enough disk space:") {
        "disk"
    } else if m.starts_with("module ") {
        "module"
    } else if m.contains("verification failed") || m.contains("checksum mismatch") {
        "verify"
    } else if m.contains("token")
        || m.contains("unauthorized")
        || matches!(http_status(&m), Some(401 | 403))
    {
        "auth"
    } else if http_status(&m).is_some() {
        "http"
    } else if [
        "connect",
        "timed out",
        "timeout",
        "dns",
        "resolve",
        "unreachable",
        "connection",
        "network",
    ]
    .iter()
    .any(|k| m.contains(k))
    {
        "network"
    } else if m.contains("invalid") || m.contains("unsupported") {
        "invalid"
    } else {
        "error"
    }
}

pub fn default_download_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn looks_like_url(s: &str) -> bool {
    validate_source(s).is_ok()
}

/// Validate the public source boundary without probing the network or executing tools.
pub fn validate_source(source: &str) -> Result<(), String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("download source is empty".into());
    }
    let local = descriptor_path(source);
    if let Some(path) = local {
        return if path.is_file() {
            Ok(())
        } else {
            Err("local torrent/Metalink file does not exist".into())
        };
    }
    let url = reqwest::Url::parse(source)
        .map_err(|_| "enter a supported URL or an existing .torrent/.metalink/.meta4 file")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(
            "credentials in URLs are not saved; use a site profile or the FTP browser login".into(),
        );
    }
    if source.contains(char::is_whitespace) {
        return Err("URL contains whitespace; encode spaces as %20".into());
    }
    match url.scheme() {
        "http" | "https" | "ftp" | "rtsp" | "mms" | "mmsh" | "mmst" if url.host_str().is_some() => {
            Ok(())
        }
        "magnet"
            if url.query_pairs().any(|(key, value)| {
                if key != "xt" {
                    return false;
                }
                if let Some(hash) = value.strip_prefix("urn:btih:") {
                    return (hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                        || (hash.len() == 32
                            && hash
                                .bytes()
                                .all(|b| b.is_ascii_alphabetic() || matches!(b, b'2'..=b'7')));
                }
                value.strip_prefix("urn:btmh:1220").is_some_and(|hash| {
                    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
                })
            }) =>
        {
            Ok(())
        }
        _ => Err(
            "unsupported download source (HTTP, FTP, torrent, Metalink, RTSP or MMS required)"
                .into(),
        ),
    }
}

/// Local descriptors only; arbitrary local files never become download sources.
pub fn descriptor_path(source: &str) -> Option<PathBuf> {
    let path = if source.starts_with("file:") {
        reqwest::Url::parse(source).ok()?.to_file_path().ok()?
    } else {
        if source.contains("://") || source.starts_with("magnet:") {
            return None;
        }
        PathBuf::from(source)
    };
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    matches!(ext.as_str(), "torrent" | "metalink" | "meta4").then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(name_from_url("https://x.org/a/b%20c.zip?x=1"), "b c.zip");
        assert_eq!(name_from_url("https://x.org/"), "download");
        assert_eq!(
            name_from_disposition("attachment; filename=\"r.pdf\"").unwrap(),
            "r.pdf"
        );
        assert_eq!(
            name_from_disposition("attachment; filename*=UTF-8''%E4%B8%AD.txt").unwrap(),
            "中.txt"
        );
    }
    #[test]
    fn disposition_follows_rfc_6266() {
        let n = |v: &str| name_from_disposition(v);
        // ';' and '=' inside a quoted string do not split the parameter.
        assert_eq!(
            n(r#"attachment; filename="a;b=c.txt""#).unwrap(),
            "a;b=c.txt"
        );
        assert_eq!(n(r#"attachment; FileName="r.pdf""#).unwrap(), "r.pdf");
        assert_eq!(n("ATTACHMENT; FILENAME=r.pdf").unwrap(), "r.pdf");
        // Quoted pairs: \" is a quote, \\ a backslash; both are then sanitised.
        assert_eq!(n(r#"attachment; filename="a\"b.txt""#).unwrap(), "a_b.txt");
        assert_eq!(n(r#"attachment; filename="a\\b.txt""#).unwrap(), "a_b.txt");
        assert_eq!(n(r#"attachment; filename="a\b.txt""#).unwrap(), "ab.txt");
        // filename* wins in either order, with a language tag, in either charset.
        assert_eq!(
            n("attachment; filename=\"x.txt\"; filename*=UTF-8'en'%E4%B8%AD.txt").unwrap(),
            "中.txt"
        );
        assert_eq!(
            n("attachment; filename*=utf-8''%E4%B8%AD.txt; filename=x.txt").unwrap(),
            "中.txt"
        );
        assert_eq!(
            n("attachment; filename*=ISO-8859-1''%E9t%E9.txt").unwrap(),
            "été.txt"
        );
        // Unknown charset or broken encoding: fall back to filename, or None without one.
        assert_eq!(
            n("attachment; filename*=koi8-r''%C1.txt; filename=f.txt").unwrap(),
            "f.txt"
        );
        assert_eq!(
            n("attachment; filename*=UTF-8''%ff.txt; filename=f.txt").unwrap(),
            "f.txt"
        );
        assert_eq!(
            n("attachment; filename*=UTF-8''%4.txt; filename=f.txt").unwrap(),
            "f.txt"
        );
        assert_eq!(
            n("attachment; filename*=UTF-8'no-second-quote; filename=f.txt").unwrap(),
            "f.txt"
        );
        assert_eq!(n("attachment; filename*=UTF-8''%ff.txt"), None);
        // Not in the extended notation at all: a plain name, but the last choice.
        assert_eq!(n("attachment; filename*=report.pdf").unwrap(), "report.pdf");
        assert_eq!(n("attachment; filename*=\"a b.pdf\"").unwrap(), "a b.pdf");
        assert_eq!(n("attachment; filename*=../../x.pdf").unwrap(), "_.._x.pdf");
        assert_eq!(
            n("attachment; filename*=bad.pdf; filename=good.pdf").unwrap(),
            "good.pdf"
        );
        assert_eq!(
            n("attachment; filename*=bad.pdf; filename*=UTF-8''good.pdf").unwrap(),
            "good.pdf"
        );
        // One quote or an unknown charset is a broken extended value, not a plain name.
        assert_eq!(n("attachment; filename*=UTF-8'report.pdf"), None);
        assert_eq!(n("attachment; filename*=koi8-r''report.pdf"), None);
        assert_eq!(n("attachment"), None);
        // Always sanitised.
        assert_eq!(n("attachment; filename=\"con.txt\"").unwrap(), "_con.txt");
        assert_eq!(
            n("attachment; filename*=UTF-8''..%2F..%2Fx.txt").unwrap(),
            "_.._x.txt"
        );
    }
    #[test]
    fn sizes_big_and_terabytes() {
        assert_eq!(parse_size("1T"), Some(1 << 40));
        assert_eq!(parse_size("1.5TB"), Some(3 << 39));
        assert_eq!(parse_size("2TiB"), Some(2 << 40));
        assert_eq!(parse_size("18446744073709551615"), Some(u64::MAX));
        assert_eq!(parse_size("9007199254740993"), Some(9007199254740993));
        assert_eq!(parse_size("9007199254740993B"), Some(9007199254740993));
        assert_eq!(parse_size("18446744073709551616"), None);
        assert_eq!(parse_size("16777216T"), None);
        assert_eq!(parse_size("1e30"), None);
        assert_eq!(parse_size("1e3"), Some(1000));
        assert_eq!(parse_size("+5K"), Some(5 * 1024));
        assert_eq!(parse_size(".5K"), Some(512));
        assert_eq!(parse_size("5. M"), Some(5 << 20));
        assert_eq!(parse_size("-0"), Some(0));
        assert_eq!(parse_size("-1T"), None);
        assert_eq!(parse_size("infT"), None);
        assert_eq!(parse_size("T"), None);
    }
    #[test]
    fn sanitize_is_a_valid_idempotent_windows_component() {
        for (input, want) in [
            ("a. .", "a"),
            ("a . . ", "a"),
            (" . a", "a"),
            ("COM0", "_COM0"),
            ("lpt0.txt", "_lpt0.txt"),
            ("CONIN$", "_CONIN$"),
            ("conout$.log", "_conout$.log"),
            ("COM\u{b9}", "_COM\u{b9}"),
            ("LPT\u{b2}.txt", "_LPT\u{b2}.txt"),
            ("com\u{b3} .x", "_com\u{b3} .x"),
            ("COM10", "COM10"),
            ("CONIN", "CONIN"),
            ("CON .txt.", "_CON .txt"),
        ] {
            assert_eq!(sanitize(input), want, "{input:?}");
        }
        let long = format!("{}\u{3000}.{}", "a".repeat(196), "txt");
        for input in [
            "a. .",
            "x.\u{3000}",
            &long,
            &"a ".repeat(150),
            "COM1. .",
            "..CON",
        ] {
            let once = sanitize(input);
            assert_eq!(sanitize(&once), once, "{input:?}");
            assert!(!once.ends_with(['.', ' ']) && once.len() <= 200, "{once:?}");
        }
    }
    #[test]
    fn unique_name_stays_within_the_length_limit() {
        let dir = tempfile::tempdir().unwrap();
        let name = format!("{}.zip", "a".repeat(196));
        assert_eq!(name.len(), 200);
        std::fs::write(dir.path().join(&name), b"x").unwrap();
        let next = unique_name(dir.path(), &name);
        assert!(
            next != name && next.len() <= 200 && next.ends_with(" (1).zip"),
            "{next}"
        );
        std::fs::write(dir.path().join(&next), b"x").unwrap();
        let again = unique_name(dir.path(), &name);
        assert!(
            again != next && again.len() <= 200 && again.ends_with(" (2).zip"),
            "{again}"
        );
        let wide = format!("{}.bin", "中".repeat(66));
        std::fs::write(dir.path().join(&wide), b"x").unwrap();
        let w = unique_name(dir.path(), &wide);
        assert!(w.len() <= 200 && w.ends_with(" (1).bin"), "{w}");
    }
    #[test]
    fn sizes() {
        assert_eq!(parse_size("2M"), Some(2 << 20));
        assert_eq!(parse_size("500k"), Some(500 * 1024));
        assert_eq!(parse_size("100"), Some(100));
        assert_eq!(parse_size("1.5MB"), Some(1572864));
        assert_eq!(parse_size(""), Some(0));
        assert_eq!(parse_size("-1"), None);
        assert_eq!(parse_size("inf"), None);
        assert_eq!(parse_size("NaN"), None);
        assert_eq!(parse_size("infK"), None);
        assert_eq!(human_eta(3725), "1:02:05");
    }
    #[test]
    fn sanitize_windows_reserved_names() {
        assert_eq!(sanitize("con"), "_con");
        assert_eq!(sanitize("CON.txt"), "_CON.txt");
        assert_eq!(sanitize("nul.tar.gz"), "_nul.tar.gz");
        assert_eq!(sanitize("NUL.tar.gz"), "_NUL.tar.gz");
        assert_eq!(sanitize("com1.txt"), "_com1.txt");
        assert_eq!(sanitize("LPT9 .log"), "_LPT9 .log");
        assert_eq!(sanitize("COM10.txt"), "COM10.txt");
        assert_eq!(sanitize("console.txt"), "console.txt");
        assert_eq!(sanitize("a/b:c"), "a_b_c");
        assert_eq!(name_from_url("https://x.org/aux"), "_aux");
    }
    #[test]
    fn sanitize_limits_length() {
        let s = sanitize(&format!("{}.zip", "a".repeat(300)));
        assert_eq!(s.len(), 200);
        assert!(s.ends_with(".zip"));
        let s = sanitize(&format!("{}.txt", "中".repeat(100)));
        assert!(s.len() <= 200 && s.len() > 190 && s.ends_with(".txt") && s.starts_with('中'));
        // Extension longer than 16 bytes is not kept specially.
        assert_eq!(
            sanitize(&format!("{}.{}", "b".repeat(250), "x".repeat(20))),
            "b".repeat(200)
        );
        assert_eq!(sanitize("short.tar.gz"), "short.tar.gz");
    }
    #[test]
    fn conflict_policies() {
        use crate::task::ConflictPolicy;
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        for p in [
            ConflictPolicy::Rename,
            ConflictPolicy::Overwrite,
            ConflictPolicy::Skip,
        ] {
            assert_eq!(resolve_conflict(d, "a.zip", p).unwrap(), "a.zip");
        }
        std::fs::write(d.join("a.zip"), b"x").unwrap();
        assert_eq!(
            resolve_conflict(d, "a.zip", ConflictPolicy::Rename).unwrap(),
            "a (1).zip"
        );
        assert_eq!(
            resolve_conflict(d, "a.zip", ConflictPolicy::Overwrite).unwrap(),
            "a.zip"
        );
        let e = resolve_conflict(d, "a.zip", ConflictPolicy::Skip).unwrap_err();
        assert!(
            e.starts_with("file exists: ") && e.ends_with("a.zip"),
            "{e}"
        );
        assert_eq!(error_code(&e), "conflict");
    }
    #[test]
    fn free_space_measures_the_volume() {
        let tmp = tempfile::tempdir().unwrap();
        let free = free_space(tmp.path()).expect("free space of a real directory");
        assert!(free > 0);
        // A folder that does not exist yet is measured on its nearest existing parent.
        assert_eq!(
            free_space(&tmp.path().join("not/made/yet")).map(|n| n > 0),
            Some(true)
        );
    }
    #[test]
    fn error_codes() {
        for (msg, code) in [
            ("duplicate: already queued as #4", "duplicate"),
            ("file exists: C:\\x\\a.zip", "conflict"),
            ("not enough disk space: need 2 GB, 1 GB free", "disk"),
            ("module example-resolver: timed out", "module"),
            ("verification failed: SHA-256 mismatch", "verify"),
            ("checksum mismatch", "verify"),
            ("HTTP 404 Not Found", "http"),
            ("server returned status 503", "http"),
            ("HTTP 401 Unauthorized", "auth"),
            ("HTTP 403 Forbidden", "auth"),
            ("error sending request: connection refused", "network"),
            ("HTTP 404 Not Found", "http"),
            ("missing or wrong token", "auth"),
            ("unauthorized", "auth"),
            ("error sending request: connection refused", "network"),
            ("operation timed out", "network"),
            ("dns error: failed to lookup address", "network"),
            ("invalid header name", "invalid"),
            ("unsupported download source", "invalid"),
            ("something odd", "error"),
            ("downloaded 4010 bytes", "error"),
        ] {
            assert_eq!(error_code(msg), code, "{msg}");
        }
    }
    #[test]
    fn url_scheme_gate() {
        assert!(looks_like_url("https://example.com/a.zip"));
        assert!(looks_like_url("  http://example.com/a.zip  "));
        assert!(looks_like_url("ftp://example.com/a.zip"));
        assert!(looks_like_url("rtsp://example.com/live"));
        assert!(looks_like_url(
            "magnet:?xt=urn:btih:0123456789012345678901234567890123456789"
        ));
        assert!(!looks_like_url("https://user:secret@example.com/file"));
        assert!(!looks_like_url("magnet:?dn=missing-hash"));
        assert!(!looks_like_url("magnet:?xt=urn:btih:"));
        assert!(!looks_like_url("magnet:?xt=urn:btih:short"));
        assert!(!looks_like_url("javascript:alert(1)"));
        assert!(!looks_like_url("https://exa mple.com/a"));
        assert!(!looks_like_url("https://"));
    }
}
