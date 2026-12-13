//! x.com / twitter.com status video resolver.
//!
//! Resolves a status URL through the public syndication endpoint (JSON, no login) to
//! direct `video/mp4` URLs on `twimg.com`, from the post's `mediaDetails` or, for
//! promoted posts, its unified card. Pure helpers are offline-testable; `resolve`
//! performs the single HTTP request.

use serde_json::Value;

/// Base of the syndication endpoint; `tweet-result` is appended by `resolve`.
pub(crate) const SYNDICATION: &str = "https://cdn.syndication.twimg.com/";

const UNAVAILABLE: &str = "x: tweet is unavailable";
const NO_VIDEO: &str = "x: tweet has no video";
const MAX_BODY: usize = 4 * 1024 * 1024;
const TITLE_CHARS: usize = 80;

/// A resolved post video: every usable variant of one media item, best first.
#[derive(Debug, Clone)]
pub(crate) struct XVideo {
    pub title: Option<String>,
    /// Never empty: mp4 variants by bitrate, highest first, then the HLS playlist.
    pub variants: Vec<XVariant>,
}

/// One downloadable form of a video. `bitrate` is 0 when the variant omits it (and for
/// the HLS playlist, `application/x-mpegURL`).
#[derive(Debug, Clone)]
pub(crate) struct XVariant {
    pub url: reqwest::Url,
    pub bitrate: u64,
    /// `1080p` from a `/1920x1080/` path segment (the shorter side), `HLS` for the
    /// playlist, else the bitrate.
    pub label: String,
}

const HOSTS: [&str; 6] = [
    "x.com",
    "twitter.com",
    "mobile.x.com",
    "mobile.twitter.com",
    "www.x.com",
    "www.twitter.com",
];

/// Status id for `/USER/status/ID[/video|photo/N]`, `/i/status/ID` and `/i/web/status/ID`
/// on the x.com and twitter.com hosts. The id must be all ASCII digits.
pub(crate) fn status_id(url: &reqwest::Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if !HOSTS.contains(&host.as_str()) {
        return None;
    }
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    let (id, tail) = match segments.as_slice() {
        ["i", "web", "status", id, tail @ ..] => (*id, tail),
        ["i", "status", id, tail @ ..] => (*id, tail),
        [user, "status", id, tail @ ..] if !user.is_empty() => (*id, tail),
        _ => return None,
    };
    if !is_digits(id) {
        return None;
    }
    match tail {
        [] => {}
        ["video" | "photo", n] if is_digits(n) => {}
        _ => return None,
    }
    Some(id.to_string())
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Token the syndication endpoint expects:
/// `((Number(id) / 1e15) * Math.PI).toString(36).replace(/(0+|\.)/g, '')`.
pub(crate) fn token(id: &str) -> String {
    let n: f64 = id.parse().unwrap_or(0.0);
    let value = (n / 1e15) * std::f64::consts::PI;
    strip_token(&radix36(value))
}

/// Removes every `0` and `.`, matching the JS `replace(/(0+|\.)/g, '')`.
fn strip_token(s: &str) -> String {
    s.chars().filter(|c| *c != '0' && *c != '.').collect()
}

const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

/// Port of V8's `DoubleToRadixCString` for a finite, non-negative value and radix 36.
fn radix36(value: f64) -> String {
    const RADIX: f64 = 36.0;
    let mut integer = value.floor();
    let mut fraction = value - integer;
    let mut delta = (0.5 * (next_up(value) - value)).max(next_up(0.0));
    let mut frac: Vec<u8> = Vec::new();
    if fraction >= delta {
        loop {
            fraction *= RADIX;
            delta *= RADIX;
            let digit = fraction as u32;
            frac.push(DIGITS[digit as usize]);
            fraction -= f64::from(digit);
            if (fraction > 0.5 || (fraction == 0.5 && digit % 2 == 1)) && fraction + delta > 1.0 {
                round_up(&mut frac, &mut integer);
                break;
            }
            if fraction < delta {
                break;
            }
        }
    }
    // Integer part: digits lost to precision become trailing zeros, as in V8.
    let mut zeros = 0usize;
    while exponent(integer / RADIX) > 0 {
        integer /= RADIX;
        zeros += 1;
    }
    let mut int_digits: Vec<u8> = Vec::new();
    loop {
        let remainder = integer % RADIX;
        int_digits.push(DIGITS[remainder as usize]);
        integer = (integer - remainder) / RADIX;
        if integer <= 0.0 {
            break;
        }
    }
    let mut out = String::new();
    out.extend(int_digits.iter().rev().map(|&b| char::from(b)));
    out.extend(std::iter::repeat_n('0', zeros));
    if !frac.is_empty() {
        out.push('.');
        out.extend(frac.iter().map(|&b| char::from(b)));
    }
    out
}

/// Carry after a rounding decision: bump the last fraction digit, dropping digits that
/// overflow, and carry into the integer part when no fraction digit is left.
fn round_up(frac: &mut Vec<u8>, integer: &mut f64) {
    while let Some(c) = frac.pop() {
        let digit = DIGITS.iter().position(|&d| d == c).unwrap_or(0);
        if digit + 1 < DIGITS.len() {
            frac.push(DIGITS[digit + 1]);
            return;
        }
    }
    *integer += 1.0;
}

/// Next representable double above a non-negative finite value.
fn next_up(value: f64) -> f64 {
    f64::from_bits(value.to_bits() + 1)
}

/// IEEE binary exponent as V8's `Double::Exponent` reports it.
fn exponent(value: f64) -> i32 {
    ((value.to_bits() >> 52) & 0x7ff) as i32 - 1075
}

/// Fetch the syndication JSON for a status id and return its video variants.
pub(crate) async fn resolve(
    client: &reqwest::Client,
    base: &reqwest::Url,
    id: &str,
) -> Result<XVideo, String> {
    let mut url = base
        .join("tweet-result")
        .map_err(|e| format!("x: bad syndication base: {e}"))?;
    url.query_pairs_mut()
        .append_pair("id", id)
        .append_pair("lang", "en")
        .append_pair("token", &token(id));
    let mut response = client
        .get(url)
        .timeout(std::time::Duration::from_secs(30))
        .header(reqwest::header::USER_AGENT, "Mozilla/5.0")
        .send()
        .await
        // The request URL carries the syndication query; keep it out of messages.
        .map_err(|e| format!("x: request failed: {}", super::request_error(e)))?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(UNAVAILABLE.into());
    }
    if !status.is_success() {
        return Err(format!("x: HTTP {}", status.as_u16()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("x: read failed: {}", super::request_error(e)))?
    {
        if body.len() + chunk.len() > MAX_BODY {
            return Err("x: response too large".into());
        }
        body.extend_from_slice(&chunk);
    }
    let json: Value =
        serde_json::from_slice(&body).map_err(|e| format!("x: invalid response: {e}"))?;
    pick_in(&json, Some(base))
}

/// Variants of the first video in the tweet's `mediaDetails`, else in its unified card,
/// else the same for its quoted tweet.
#[cfg(test)]
pub(crate) fn pick(json: &Value) -> Result<XVideo, String> {
    pick_in(json, None)
}

/// [`pick`], also trusting media on the `base` origin (the syndication endpoint used).
fn pick_in(json: &Value, base: Option<&reqwest::Url>) -> Result<XVideo, String> {
    if matches!(
        json.get("__typename").and_then(Value::as_str),
        Some("TweetTombstone" | "TweetUnavailable")
    ) {
        return Err(UNAVAILABLE.into());
    }
    if !json.as_object().is_some_and(|o| !o.is_empty()) {
        return Err(UNAVAILABLE.into());
    }
    let quoted = json.get("quoted_tweet").filter(|q| q.is_object());
    std::iter::once(json)
        .chain(quoted)
        .find_map(|tweet| {
            let variants = video_in(tweet, base)?;
            Some(XVideo {
                title: title_of(tweet),
                variants,
            })
        })
        .ok_or_else(|| NO_VIDEO.to_string())
}

/// Variants of the tweet's first video: `mediaDetails` first, then the media of its
/// unified card (promoted posts carry their video only there).
fn video_in(tweet: &Value, base: Option<&reqwest::Url>) -> Option<Vec<XVariant>> {
    let details = tweet.get("mediaDetails").and_then(Value::as_array);
    if let Some(found) = details
        .into_iter()
        .flatten()
        .find_map(|item| variants_of(item, base))
    {
        return Some(found);
    }
    let card = unified_card(tweet)?;
    card_media(&card)
        .into_iter()
        .find_map(|item| variants_of(item, base))
}

/// The unified card, a JSON document stored as a string in
/// `card.binding_values.unified_card.string_value`. `None` when absent or not JSON.
fn unified_card(tweet: &Value) -> Option<Value> {
    let raw = tweet
        .pointer("/card/binding_values/unified_card/string_value")?
        .as_str()?;
    serde_json::from_str(raw).ok()
}

/// The card's `media_entities` in `components` order (a component object of type
/// `media` names its media key in `data.id`), then the remaining entities in map order.
fn card_media(card: &Value) -> Vec<&Value> {
    let Some(entities) = card.get("media_entities").and_then(Value::as_object) else {
        return Vec::new();
    };
    let objects = card.get("component_objects");
    let mut keys: Vec<&str> = card
        .get("components")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|name| objects?.get(name))
        .filter(|object| object.get("type").and_then(Value::as_str) == Some("media"))
        .filter_map(|object| object.pointer("/data/id").and_then(Value::as_str))
        .collect();
    for key in entities.keys() {
        if !keys.contains(&key.as_str()) {
            keys.push(key);
        }
    }
    keys.iter().filter_map(|key| entities.get(*key)).collect()
}

/// Trusted variants of one media item: mp4 by bitrate, highest first (a missing
/// bitrate counts as 0), then the first HLS playlist. `None` when there is none.
fn variants_of(item: &Value, base: Option<&reqwest::Url>) -> Option<Vec<XVariant>> {
    let variants = item
        .pointer("/video_info/variants")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let mut mp4: Vec<(u64, reqwest::Url)> = Vec::new();
    let mut playlist = None;
    for variant in variants {
        let Some(url) = variant
            .get("url")
            .and_then(Value::as_str)
            .and_then(|raw| trusted_url(raw, base))
        else {
            continue;
        };
        match variant.get("content_type").and_then(Value::as_str) {
            Some("video/mp4") => {
                let bitrate = variant.get("bitrate").and_then(Value::as_u64).unwrap_or(0);
                if !mp4.iter().any(|(_, u)| *u == url) {
                    mp4.push((bitrate, url));
                }
            }
            Some("application/x-mpegURL") => {
                playlist.get_or_insert(url);
            }
            _ => {}
        }
    }
    // Stable: equal bitrates keep the response's order.
    mp4.sort_by_key(|(bitrate, _)| std::cmp::Reverse(*bitrate));
    let mut out: Vec<XVariant> = mp4
        .into_iter()
        .map(|(bitrate, url)| XVariant {
            label: label(&url, bitrate),
            url,
            bitrate,
        })
        .collect();
    out.extend(playlist.map(|url| XVariant {
        url,
        bitrate: 0,
        label: "HLS".into(),
    }));
    (!out.is_empty()).then_some(out)
}

/// `720p` for a `/1280x720/` or `/720x1280/` path segment, else the bitrate.
fn label(url: &reqwest::Url, bitrate: u64) -> String {
    let size = url
        .path_segments()
        .into_iter()
        .flatten()
        .find_map(|segment| {
            let (w, h) = segment.split_once('x')?;
            if !(is_digits(w) && is_digits(h)) {
                return None;
            }
            Some(w.parse::<u64>().ok()?.min(h.parse::<u64>().ok()?))
        });
    match size {
        Some(lines) => format!("{lines}p"),
        None if bitrate > 0 => format!("{} kbit/s", bitrate / 1000),
        None => "mp4".into(),
    }
}

/// HTTPS URLs on `twimg.com` or one of its subdomains on the default port, or on the
/// `base` origin. URLs with user info are never trusted.
fn trusted_url(raw: &str, base: Option<&reqwest::Url>) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw).ok()?;
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if base.is_some_and(|b| b.origin() == url.origin()) {
        return Some(url);
    }
    let trusted_host = url
        .host_str()
        .is_some_and(|h| h == "twimg.com" || h.ends_with(".twimg.com"));
    (url.scheme() == "https" && url.port().is_none() && trusted_host).then_some(url)
}

/// First line of the tweet text without trailing t.co links, at most 80 characters.
/// Falls back to `x-<screen_name>` when the text is empty.
fn title_of(tweet: &Value) -> Option<String> {
    let text = tweet.get("text").and_then(Value::as_str).unwrap_or("");
    let mut words: Vec<&str> = text
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect();
    while words.last().is_some_and(|w| is_tco(w)) {
        words.pop();
    }
    let title: String = words.join(" ").chars().take(TITLE_CHARS).collect();
    let title = title.trim_end();
    if title.is_empty() {
        return tweet
            .pointer("/user/screen_name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| format!("x-{s}"));
    }
    Some(title.to_string())
}

fn is_tco(word: &str) -> bool {
    word.starts_with("https://t.co/") || word.starts_with("http://t.co/")
}

#[cfg(test)]
mod tests;
