//! Content-Disposition file names (RFC 6266, with the extended notation of RFC 5987 / RFC 8187).
use super::sanitize;

/// One `name=value` parameter; the name is lower-cased and the value is unquoted.
fn params(header: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut chars = header.chars().peekable();
    loop {
        let mut name = String::new();
        let mut value = String::new();
        let mut has_value = false;
        // One segment, up to a ';' that is not inside a quoted string.
        while let Some(&c) = chars.peek() {
            match c {
                ';' => break,
                '=' if !has_value => {
                    chars.next();
                    has_value = true;
                    while chars.peek().is_some_and(|c| c.is_whitespace()) {
                        chars.next();
                    }
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        while let Some(q) = chars.next() {
                            match q {
                                '"' => break,
                                '\\' => value.extend(chars.next()),
                                _ => value.push(q),
                            }
                        }
                        // Anything between the closing quote and the ';' is ignored.
                        while chars.peek().is_some_and(|&c| c != ';') {
                            chars.next();
                        }
                    }
                }
                _ => {
                    chars.next();
                    if has_value {
                        value.push(c);
                    } else {
                        name.push(c);
                    }
                }
            }
        }
        if has_value {
            out.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
        if chars.next().is_none() {
            return out;
        }
    }
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// `charset'language'value-chars`. `None` for a malformed value, a bad escape, bytes that are not
/// valid in the charset or a charset other than UTF-8, ISO-8859-1 and US-ASCII.
fn ext_value(v: &str) -> Option<String> {
    let mut parts = v.splitn(3, '\'');
    let (charset, _language, text) = (parts.next()?, parts.next()?, parts.next()?);
    let (latin1, ascii) = match charset.to_ascii_lowercase().as_str() {
        "utf-8" => (false, false),
        "iso-8859-1" => (true, false),
        "us-ascii" => (false, true),
        _ => return None,
    };
    let mut bytes = Vec::with_capacity(text.len());
    let raw = text.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let hi = hex(*raw.get(i + 1)?)?;
            let lo = hex(*raw.get(i + 2)?)?;
            bytes.push(hi << 4 | lo);
            i += 3;
        } else if latin1 && raw[i] >= 0x80 {
            // A raw non-ASCII character is only valid when it is one Latin-1 character.
            let c = text[i..].chars().next()?;
            bytes.push(u8::try_from(u32::from(c)).ok()?);
            i += c.len_utf8();
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    if latin1 {
        Some(bytes.iter().map(|&b| b as char).collect())
    } else if ascii && !bytes.is_ascii() {
        None
    } else {
        String::from_utf8(bytes).ok()
    }
}

/// A header value as text for file names. `HeaderValue::to_str` accepts visible ASCII only, yet
/// servers commonly send raw UTF-8 in `filename="..."`; valid UTF-8 is kept as it is and each byte
/// that is not part of a valid UTF-8 sequence becomes `_`.
pub fn header_text(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    for chunk in raw.utf8_chunks() {
        out.push_str(chunk.valid());
        out.extend(std::iter::repeat_n('_', chunk.invalid().len()));
    }
    out
}

/// File name from a Content-Disposition value. `filename*` wins over `filename`; a `filename*`
/// with an unknown charset or a broken encoding is skipped. Some servers put a plain name into
/// `filename*`; without any quote it cannot be an extended value, so it is used as it is when there
/// is nothing better. The result is always sanitised.
pub fn name_from_disposition(v: &str) -> Option<String> {
    let params = params(v);
    let usable = |name: &str, decode: fn(&str) -> Option<String>| {
        params
            .iter()
            .filter(|(n, _)| n == name)
            .filter_map(|(_, value)| decode(value))
            .map(|n| sanitize(&n))
            .find(|n| !n.is_empty())
    };
    usable("filename*", ext_value)
        .or_else(|| usable("filename", |v| Some(v.to_string())))
        .or_else(|| usable("filename*", |v| (!v.contains('\'')).then(|| v.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_bytes(raw: &[u8]) -> Option<String> {
        name_from_disposition(&header_text(raw))
    }

    #[test]
    fn us_ascii_charset_is_accepted() {
        let n = |v: &str| name_from_disposition(v);
        assert_eq!(
            n("attachment; filename*=us-ascii''a%20b.txt").as_deref(),
            Some("a b.txt")
        );
        assert_eq!(
            n("attachment; filename*=US-ASCII'en'report.pdf; filename=x.pdf").as_deref(),
            Some("report.pdf")
        );
        // A byte above 0x7F is not US-ASCII: fall back to filename, or None without one.
        assert_eq!(
            n("attachment; filename*=us-ascii''%E4.txt; filename=f.txt").as_deref(),
            Some("f.txt")
        );
        assert_eq!(
            n("attachment; filename*=us-ascii''中.txt; filename=f.txt").as_deref(),
            Some("f.txt")
        );
        assert_eq!(n("attachment; filename*=us-ascii''%E4.txt"), None);
    }

    #[test]
    fn raw_utf8_in_the_header_keeps_the_name() {
        let raw = "attachment; filename=\"中文.txt\"";
        assert_eq!(header_text(raw.as_bytes()), raw);
        assert_eq!(from_bytes(raw.as_bytes()).as_deref(), Some("中文.txt"));
        assert_eq!(
            from_bytes("attachment; filename=報告 2024.pdf".as_bytes()).as_deref(),
            Some("報告 2024.pdf")
        );
        // filename* still wins over a raw UTF-8 filename, in either order (RFC 6266).
        for v in [
            "attachment; filename=\"中文.txt\"; filename*=UTF-8''%E2%82%AC.txt",
            "attachment; filename*=UTF-8''%E2%82%AC.txt; filename=\"中文.txt\"",
        ] {
            assert_eq!(from_bytes(v.as_bytes()).as_deref(), Some("€.txt"), "{v}");
        }
        // A raw UTF-8 filename is used when filename* cannot be decoded.
        assert_eq!(
            from_bytes("attachment; filename*=UTF-8''%ff.txt; filename=\"中文.txt\"".as_bytes())
                .as_deref(),
            Some("中文.txt")
        );
    }

    #[test]
    fn bytes_that_are_not_utf8_become_underscores() {
        assert_eq!(header_text(b""), "");
        assert_eq!(header_text(b"plain"), "plain");
        assert_eq!(header_text(b"\xE4\xB8\xADx\xFF"), "中x_");
        // A cut sequence: one '_' per byte.
        assert_eq!(header_text(b"x\xE4\xB8"), "x__");
        assert_eq!(header_text(b"\xE4\xB8x"), "__x");
        // Latin-1 "ärger" and a lone continuation byte.
        assert_eq!(
            from_bytes(b"attachment; filename=\"\xE4rger.txt\"").as_deref(),
            Some("_rger.txt")
        );
        assert_eq!(
            from_bytes(b"attachment; filename=a\x80b.txt").as_deref(),
            Some("a_b.txt")
        );
        // The result is still sanitised.
        assert_eq!(
            from_bytes(b"attachment; filename=\"..\\\\\xFF/x.txt\"").as_deref(),
            Some("___x.txt")
        );
    }
}
