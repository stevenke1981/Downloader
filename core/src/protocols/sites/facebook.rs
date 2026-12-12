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
    /// Per `media` entry: the video ids found in the JSON object that holds it.
    pub owners: Vec<Vec<String>>,
    pub title: Option<String>,
    /// Numeric video id of the page's canonical (`og:url`) link.
    pub canonical_id: Option<String>,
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
    let mut found: Vec<(usize, Quality, String, usize)> = Vec::new();
    for (rank, (key, quality)) in KEYS.into_iter().enumerate() {
        let needle = format!("\"{key}\"");
        let mut from = 0;
        while let Some(at) = html[from..].find(&needle) {
            let start = from + at;
            let after = start + needle.len();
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
            {
                found.push((start, quality, value, rank));
            }
        }
    }
    let positions: Vec<usize> = found.iter().map(|(p, ..)| *p).collect();
    let mut owners_at = owners(html, &positions);
    let mut media: Vec<(Quality, String)> = Vec::new();
    let mut owners_of: Vec<Vec<String>> = Vec::new();
    // Key preference (HD keys first), then page order.
    let mut order: Vec<usize> = (0..found.len()).collect();
    order.sort_by_key(|i| (found[*i].3, found[*i].0));
    for i in order {
        let (_, quality, value, _) = &found[i];
        let ids = std::mem::take(&mut owners_at[i]);
        match media.iter().position(|(_, v)| v == value) {
            Some(at) => owners_of[at].extend(ids),
            None => {
                media.push((*quality, value.clone()));
                owners_of.push(ids);
            }
        }
    }
    let canonical_id = meta_content(html, "og:url")
        .and_then(|u| Url::parse(&decode_entities(&u)).ok())
        .and_then(|u| target(&u))
        .map(|t| t.id)
        .filter(|id| is_digits(id));
    Page {
        media,
        owners: owners_of,
        title: title(html),
        canonical_id,
    }
}

/// Largest JSON object searched for video ids.
const OBJECT_LIMIT: usize = 1 << 20;
const ID_KEYS: [&str; 4] = ["id", "video_id", "videoId", "videoID"];

/// For each position (a key inside a `<script>` JSON blob), the video ids of the
/// innermost enclosing JSON object that names any; empty when none does.
fn owners(html: &str, positions: &[usize]) -> Vec<Vec<String>> {
    let mut result = vec![Vec::new(); positions.len()];
    let mut from = 0;
    while let Some(open) = html[from..].find("<script") {
        let Some(tag_end) = html[from + open..].find('>') else {
            break;
        };
        let begin = from + open + tag_end + 1;
        let end = html[begin..]
            .find("</script>")
            .map_or(html.len(), |e| begin + e);
        from = end;
        let inside: Vec<usize> = (0..positions.len())
            .filter(|i| (begin..end).contains(&positions[*i]))
            .collect();
        if inside.is_empty() {
            continue;
        }
        let block = &html[begin..end];
        let relative: Vec<usize> = inside.iter().map(|i| positions[*i] - begin).collect();
        for (slot, ids) in inside.into_iter().zip(enclosing_ids(block, &relative)) {
            result[slot] = ids;
        }
    }
    result
}

/// String-aware pass over a JSON blob: the ids of the innermost enclosing object that
/// has any, for each of `targets` (byte offsets).
fn enclosing_ids(block: &str, targets: &[usize]) -> Vec<Vec<String>> {
    let bytes = block.as_bytes();
    let mut order: Vec<usize> = (0..targets.len()).collect();
    order.sort_by_key(|i| targets[*i]);
    let mut stacks: Vec<Vec<usize>> = vec![Vec::new(); targets.len()];
    let mut ends: std::collections::HashMap<usize, usize> = Default::default();
    let (mut stack, mut next) = (Vec::<usize>::new(), 0);
    let (mut in_string, mut escaped) = (false, false);
    for (i, &b) in bytes.iter().enumerate() {
        while next < order.len() && targets[order[next]] <= i {
            stacks[order[next]] = stack.clone();
            next += 1;
        }
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => stack.push(i),
            b'}' => {
                if let Some(start) = stack.pop() {
                    ends.insert(start, i + 1);
                }
            }
            _ => {}
        }
    }
    for i in order.iter().skip(next) {
        stacks[*i] = stack.clone();
    }
    stacks
        .into_iter()
        .map(|stack| {
            for start in stack.iter().rev().take(8) {
                let end = ends.get(start).copied().unwrap_or(block.len());
                if end - start > OBJECT_LIMIT {
                    return Vec::new();
                }
                let ids = ids_in(&block[*start..end]);
                if !ids.is_empty() {
                    return ids;
                }
            }
            Vec::new()
        })
        .collect()
}

/// Values of `"id":"N"`-style keys with all-digit values.
fn ids_in(text: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for key in ID_KEYS {
        let needle = format!("\"{key}\":\"");
        let mut from = 0;
        while let Some(at) = text[from..].find(&needle) {
            let value = from + at + needle.len();
            from = value;
            let digits = text[value..].split('"').next().unwrap_or("");
            if is_digits(digits) && !ids.iter().any(|i| i == digits) {
                ids.push(digits.to_string());
            }
        }
    }
    ids
}

/// The media entries that belong to video `id` (`None`: not known). When ids are known
/// and none of the page's entries is tied to it, the page has other videos and guessing
/// would download the wrong one.
pub(crate) fn candidates<'a>(
    page: &'a Page,
    id: Option<&str>,
) -> Result<Vec<&'a (Quality, String)>, String> {
    let all = page.media.iter().zip(&page.owners);
    let bound: Vec<_> = match id {
        Some(id) => all
            .clone()
            .filter(|(_, ids)| ids.iter().any(|i| i == id))
            .map(|(m, _)| m)
            .collect(),
        None => Vec::new(),
    };
    if !bound.is_empty() {
        return Ok(bound);
    }
    let known: Vec<&Vec<String>> = page.owners.iter().filter(|o| !o.is_empty()).collect();
    // One video, or nothing to tell them apart by: as the page says.
    if known.is_empty() || (id.is_none() && known.iter().all(|o| *o == known[0])) {
        return Ok(page.media.iter().collect());
    }
    Err("facebook: cannot tell which video on the page is the linked one; refusing to guess".into())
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
