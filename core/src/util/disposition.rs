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
/// valid in the charset or a charset other than UTF-8 and ISO-8859-1.
fn ext_value(v: &str) -> Option<String> {
    let mut parts = v.splitn(3, '\'');
    let (charset, _language, text) = (parts.next()?, parts.next()?, parts.next()?);
    let latin1 = match charset.to_ascii_lowercase().as_str() {
        "utf-8" => false,
        "iso-8859-1" => true,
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
    } else {
        String::from_utf8(bytes).ok()
    }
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
