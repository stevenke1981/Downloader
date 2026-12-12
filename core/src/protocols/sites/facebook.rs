//! Facebook Reels and videos: public page URLs and the progressive MP4 URLs embedded
//! in the page's JSON.
//!
//! Only what the page itself carries is used: the HD progressive URL
//! (`browser_native_hd_url`), else the SD one. No signature JavaScript and no DRM
//! (DASH manifests are ignored). Pure helpers are offline-testable; the page request
//! lives in `protocols::media::site::facebook`.
use reqwest::Url;

pub(crate) const WEB: &str = "https://www.facebook.com/";
pub(crate) const SHORT: &str = "https://fb.watch/";

const HOSTS: [&str; 5] = [
    "facebook.com",
    "www.facebook.com",
    "m.facebook.com",
    "mbasic.facebook.com",
    "web.facebook.com",
];

/// A recognised item page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    /// Numeric video id, share code or fb.watch code.
    pub id: String,
    /// Path (and query) to request on the web or short-link origin.
    pub path: String,
    /// An `fb.watch` short link.
    pub short: bool,
    /// File stem used when the page has no usable title.
    pub fallback: String,
}

/// Quality of an embedded progressive URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quality {
    Hd,
    Sd,
}

/// What the page tells us.
#[derive(Debug, Default)]
pub(crate) struct Page {
    /// Embedded progressive URLs, HD first, unfiltered.
    pub media: Vec<(Quality, String)>,
    pub title: Option<String>,
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_code(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_user(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// `/reel/ID`, `/share/r/CODE`, `/share/v/CODE`, `/watch?v=ID`, `/USER/videos/ID` on the
/// Facebook web hosts, and `fb.watch/CODE`.
pub(crate) fn target(url: &Url) -> Option<Target> {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let mut segments: Vec<&str> = url.path_segments()?.collect();
    if segments.last() == Some(&"") {
        segments.pop();
    }
    if host == "fb.watch" {
        return match segments.as_slice() {
            [code] if is_code(code) => Some(Target {
                id: (*code).into(),
                path: format!("/{code}/"),
                short: true,
                fallback: format!("facebook_reel_{code}"),
            }),
            _ => None,
        };
    }
    if !HOSTS.contains(&host.as_str()) {
        return None;
    }
    let target = |id: &str, path: String, kind: &str| Target {
        id: id.into(),
        path,
        short: false,
        fallback: format!("facebook_{kind}_{id}"),
    };
    match segments.as_slice() {
        ["reel", id] if is_digits(id) => Some(target(id, format!("/reel/{id}"), "reel")),
        ["share", kind @ ("r" | "v"), code] if is_code(code) => {
            let name = if *kind == "r" { "reel" } else { "video" };
            Some(target(code, format!("/share/{kind}/{code}/"), name))
        }
        ["watch"] => {
            let (_, id) = url.query_pairs().find(|(k, _)| k == "v")?;
            is_digits(&id).then(|| target(&id, format!("/watch/?v={id}"), "video"))
        }
        [user, "videos", id] if is_user(user) && is_digits(id) => {
            Some(target(id, format!("/{user}/videos/{id}"), "video"))
        }
        _ => None,
    }
}

/// HTTPS URLs on Facebook's CDN (`fbcdn.net` and its subdomains), or on `base`
/// (a test server).
pub(crate) fn is_cdn(url: &Url, base: Option<&Url>) -> bool {
    if base.is_some_and(|b| b.origin() == url.origin()) {
        return true;
    }
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url
            .host_str()
            .is_some_and(|h| h == "fbcdn.net" || h.ends_with(".fbcdn.net"))
}

/// Facebook's own pages: where a redirect may lead and where the cookie may go.
pub(crate) fn is_page_host(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.host_str().is_some_and(|h| {
            let h = h.to_ascii_lowercase();
            h == "facebook.com" || h.ends_with(".facebook.com") || h == "fb.watch"
        })
}

/// Whether a final URL is a login or checkpoint wall.
pub(crate) fn is_login_wall(url: &Url) -> bool {
    let path = url.path();
    path.starts_with("/login") || path.starts_with("/checkpoint") || path.starts_with("/recover")
}

const KEYS: [(&str, Quality); 6] = [
    ("browser_native_hd_url", Quality::Hd),
    ("playable_url_quality_hd", Quality::Hd),
    ("hd_src", Quality::Hd),
    ("browser_native_sd_url", Quality::Sd),
    ("playable_url", Quality::Sd),
    ("sd_src", Quality::Sd),
];

/// Read the embedded progressive URLs and the page title from the HTML.
pub(crate) fn parse_page(html: &str) -> Page {
    let mut media = Vec::new();
    for (key, quality) in KEYS {
        let needle = format!("\"{key}\"");
        let mut from = 0;
        while let Some(found) = html[from..].find(&needle) {
            let after = from + found + needle.len();
            from = after;
            let rest = html[after..].trim_start();
            let Some(rest) = rest.strip_prefix(':') else {
                continue;
            };
            let rest = rest.trim_start();
            if !rest.starts_with('"') {
                continue;
            }
            let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<String>();
            if let Some(Ok(value)) = stream.next()
                && !value.is_empty()
                && !media.iter().any(|(_, v)| *v == value)
            {
                media.push((quality, value));
            }
        }
    }
    Page {
        media,
        title: title(html),
    }
}

/// `og:title`, else `<title>`, entity-decoded; generic Facebook titles are dropped.
fn title(html: &str) -> Option<String> {
    let raw = meta_content(html, "og:title").or_else(|| {
        let start = html.find("<title")?;
        let open = html[start..].find('>')? + start + 1;
        let end = html[open..].find("</title>")? + open;
        Some(html[open..end].to_string())
    })?;
    let decoded = decode_entities(&raw);
    let line = decoded.lines().next().unwrap_or("").trim();
    let line = line
        .strip_suffix("| Facebook")
        .or_else(|| line.strip_suffix("- Facebook"))
        .unwrap_or(line)
        .trim();
    let line = match line.split_once('|') {
        Some((first, rest)) if is_statistics(first) => rest.trim(),
        _ if is_statistics(line) => "",
        _ => line,
    };
    let lower = line.to_ascii_lowercase();
    let generic = line.is_empty()
        || lower == "facebook"
        || lower.contains("log in")
        || lower.contains("log into")
        || lower.contains("sign up");
    (!generic).then(|| line.to_string())
}

/// A leading `2.8M views · 1.3K reactions` segment: every `·` part is a number and a
/// counter word, so a title that merely mentions views is not one.
fn is_statistics(segment: &str) -> bool {
    const WORDS: [&str; 10] = [
        "view",
        "views",
        "reaction",
        "reactions",
        "like",
        "likes",
        "comment",
        "comments",
        "share",
        "shares",
    ];
    let parts: Vec<&str> = segment.split('·').map(str::trim).collect();
    !parts.is_empty()
        && parts.iter().all(|part| {
            part.split_once(' ').is_some_and(|(number, word)| {
                number.starts_with(|c: char| c.is_ascii_digit())
                    && number.chars().all(|c| {
                        c.is_ascii_digit()
                            || matches!(c, '.' | ',' | 'K' | 'M' | 'B' | 'k' | 'm' | 'b')
                    })
                    && WORDS.contains(&word.to_ascii_lowercase().as_str())
            })
        })
}

fn meta_content(html: &str, property: &str) -> Option<String> {
    let mut from = 0;
    while let Some(found) = html[from..].find("<meta") {
        let start = from + found;
        let end = html[start..].find('>')? + start;
        let tag = &html[start..end];
        from = end;
        if attribute(tag, "property").as_deref() == Some(property) {
            return attribute(tag, "content");
        }
    }
    None
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(found) = tag[from..].find(name) {
        let at = from + found;
        from = at + name.len();
        let before_ok = tag[..at]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace());
        let rest = tag[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        if !before_ok {
            continue;
        }
        let body = &rest[1..];
        return Some(body[..body.find(quote)?].to_string());
    }
    None
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest.find(';').filter(|e| *e <= 10).and_then(|end| {
            let name = &rest[1..end];
            let ch = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((ch, end + 1))
        });
        match decoded {
            Some((ch, used)) => {
                out.push(ch);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests;
