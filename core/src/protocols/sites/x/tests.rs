use super::*;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn url(s: &str) -> reqwest::Url {
    reqwest::Url::parse(s).unwrap()
}

/// Reference values from JavaScript (Node): the expression in `token`'s doc comment.
#[test]
fn token_matches_javascript() {
    for (id, expected) in [
        ("1628832338187636740", "3y54libozsy"),
        ("20", "6dq1a2xwd93"),
        ("1854190823112450048", "4ht41hzjdqv"),
        ("463440424141459456", "14fxvks611f"),
    ] {
        assert_eq!(token(id), expected, "id {id}");
    }
}

#[test]
fn status_id_accepts_known_forms() {
    let id = "1234567890123456789";
    for u in [
        format!("https://x.com/user/status/{id}"),
        format!("https://twitter.com/user/status/{id}?s=20"),
        format!("https://mobile.x.com/user/status/{id}"),
        format!("https://mobile.twitter.com/user/status/{id}"),
        format!("https://www.x.com/user/status/{id}"),
        format!("https://www.twitter.com/user/status/{id}/video/1"),
        format!("https://x.com/user/status/{id}/photo/2"),
        format!("https://x.com/i/status/{id}"),
        format!("https://x.com/i/web/status/{id}"),
        format!("https://X.COM/user/status/{id}"),
    ] {
        assert_eq!(status_id(&url(&u)).as_deref(), Some(id), "{u}");
    }
}

#[test]
fn status_id_rejects_other_urls() {
    for u in [
        "https://x.com/someuser",
        "https://x.com/user/status/abc",
        "https://x.com/user/status/12a",
        "https://x.com/user/status/",
        "https://x.com/user/status/123/retweets",
        "https://x.com/user/status/123/video/x",
        "https://x.com/i/status/",
        "https://example.com/user/status/123",
        "https://x.com.evil.com/user/status/123",
        "https://notx.com/user/status/123",
        "ftp://x.com/user/status/123",
        "https://x.com//status/123",
    ] {
        assert_eq!(status_id(&url(u)), None, "{u}");
    }
}

#[test]
fn radix36_integer_part() {
    assert_eq!(radix36(0.0), "0");
    assert_eq!(radix36(35.0), "z");
    assert_eq!(radix36(36.0), "10");
    assert_eq!(radix36(1295.0), "zz");
    // 36^10 is exact in a double and renders as 1 followed by ten zeros.
    assert_eq!(radix36(3_656_158_440_062_976.0), "10000000000");
}

#[test]
fn radix36_fraction_part() {
    assert_eq!(radix36(0.5), "0.i");
    assert_eq!(radix36(0.25), "0.9");
    assert_eq!(radix36(1.5), "1.i");
}

#[test]
fn strip_rule_removes_zeros_and_dots() {
    assert_eq!(strip_token("1.i0"), "1i");
    assert_eq!(strip_token("10000000000"), "1");
    assert_eq!(strip_token("0.i"), "i");
}

#[test]
fn token_has_no_zero_or_dot_and_is_radix36() {
    for id in [
        "1",
        "20",
        "1234567890123456789",
        "1900000000000000000",
        "9999999999999999999",
    ] {
        let t = token(id);
        assert!(!t.is_empty(), "{id}");
        assert!(!t.contains('0') && !t.contains('.'), "{id} -> {t}");
        assert!(
            t.bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()),
            "{id} -> {t}"
        );
        assert_eq!(t, token(id), "deterministic");
    }
}

#[test]
fn token_is_based_on_the_scaled_value() {
    // id 1e15 scales to PI, whose integer part is 3 in every radix.
    assert!(token("1000000000000000").starts_with('3'));
    assert_eq!(
        token("1000000000000000"),
        strip_token(&radix36(std::f64::consts::PI))
    );
}

#[test]
fn exponent_matches_binary_exponent() {
    // 1.0 = 2^52 * 2^-52 and 2^53 = 2^52 * 2^1, using V8's 53-bit significand view.
    assert_eq!(exponent(1.0), -52);
    assert_eq!(exponent(2f64.powi(52)), 0);
    assert_eq!(exponent(2f64.powi(53)), 1);
}

fn fixture_tweet() -> Value {
    json!({
        "__typename": "Tweet",
        "text": "Look at this https://t.co/abcdef",
        "user": {"screen_name": "someone"},
        "mediaDetails": [{
            "type": "video",
            "video_info": {"variants": [
                {"bitrate": 320000, "content_type": "video/mp4",
                 "url": "https://video.twimg.com/ext_tw_video/1/pu/vid/320x568/a.mp4?tag=12"},
                {"content_type": "application/x-mpegURL",
                 "url": "https://video.twimg.com/ext_tw_video/1/pl/playlist.m3u8"},
                {"bitrate": 2176000, "content_type": "video/mp4",
                 "url": "https://video.twimg.com/ext_tw_video/1/pu/vid/720x1280/b.mp4?tag=12"},
                {"bitrate": 832000, "content_type": "video/mp4",
                 "url": "https://video.twimg.com/ext_tw_video/1/pu/vid/480x854/c.mp4?tag=12"}
            ]}
        }]
    })
}

#[test]
fn pick_chooses_highest_bitrate_mp4() {
    let video = pick(&fixture_tweet()).unwrap();
    assert_eq!(video.bitrate, 2_176_000);
    assert!(video.url.as_str().contains("720x1280/b.mp4"));
    assert_eq!(video.title.as_deref(), Some("Look at this"));
}

#[test]
fn pick_accepts_animated_gif_with_missing_bitrate() {
    let json = json!({
        "__typename": "Tweet",
        "text": "",
        "user": {"screen_name": "gifer"},
        "mediaDetails": [{
            "type": "animated_gif",
            "video_info": {"variants": [
                {"content_type": "video/mp4",
                 "url": "https://video.twimg.com/tweet_video/abc.mp4"}
            ]}
        }]
    });
    let video = pick(&json).unwrap();
    assert_eq!(video.bitrate, 0);
    assert_eq!(video.title.as_deref(), Some("x-gifer"));
}

#[test]
fn pick_falls_back_to_quoted_tweet() {
    let json = json!({
        "__typename": "Tweet",
        "text": "Quoting this",
        "user": {"screen_name": "outer"},
        "mediaDetails": [{"type": "photo"}],
        "quoted_tweet": {
            "__typename": "Tweet",
            "text": "The inner clip\nsecond line",
            "user": {"screen_name": "inner"},
            "mediaDetails": [{
                "type": "video",
                "video_info": {"variants": [
                    {"bitrate": 900000, "content_type": "video/mp4",
                     "url": "https://video.twimg.com/inner.mp4"}
                ]}
            }]
        }
    });
    let video = pick(&json).unwrap();
    assert!(video.url.as_str().ends_with("/inner.mp4"));
    assert_eq!(video.title.as_deref(), Some("The inner clip"));
}

#[test]
fn pick_reports_tombstone_as_unavailable() {
    for typename in ["TweetTombstone", "TweetUnavailable"] {
        let json = json!({"__typename": typename, "tombstone": {"text": {}}});
        assert_eq!(pick(&json).unwrap_err(), "x: tweet is unavailable");
    }
    assert_eq!(pick(&json!({})).unwrap_err(), "x: tweet is unavailable");
    assert_eq!(pick(&Value::Null).unwrap_err(), "x: tweet is unavailable");
}

#[test]
fn pick_falls_back_to_the_hls_playlist() {
    let json = json!({
        "text": "live",
        "mediaDetails": [{
            "type": "video",
            "video_info": {"variants": [
                {"content_type": "application/x-mpegURL", "url": "https://example.com/p.m3u8"},
                {"content_type": "application/x-mpegURL",
                 "url": "https://video.twimg.com/1/pl/playlist.m3u8"}
            ]}
        }]
    });
    let video = pick(&json).unwrap();
    assert_eq!(
        video.url.as_str(),
        "https://video.twimg.com/1/pl/playlist.m3u8"
    );
    assert_eq!(video.bitrate, 0);
}

#[test]
fn pick_reports_missing_video() {
    let json = json!({
        "__typename": "Tweet",
        "text": "just words",
        "mediaDetails": [{"type": "photo", "video_info": null}]
    });
    assert_eq!(pick(&json).unwrap_err(), "x: tweet has no video");
}

#[test]
fn pick_rejects_untrusted_hosts_and_schemes() {
    let json = json!({
        "__typename": "Tweet",
        "text": "x",
        "mediaDetails": [{
            "type": "video",
            "video_info": {"variants": [
                {"bitrate": 9, "content_type": "video/mp4", "url": "https://example.com/v.mp4"},
                {"bitrate": 8, "content_type": "video/mp4", "url": "https://eviltwimg.com/v.mp4"},
                {"bitrate": 7, "content_type": "video/mp4", "url": "http://video.twimg.com/v.mp4"}
            ]}
        }]
    });
    assert_eq!(pick(&json).unwrap_err(), "x: tweet has no video");
}

#[test]
fn title_is_capped_and_char_safe() {
    let long = "é".repeat(120);
    let json = json!({"text": long, "mediaDetails": []});
    let title = title_of(&json).unwrap();
    assert_eq!(title.chars().count(), TITLE_CHARS);
    assert!(title.chars().all(|c| c == 'é'));
}

#[tokio::test]
async fn resolve_sends_token_and_parses_response() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let body = fixture_tweet().to_string();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buf = [0u8; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = socket.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
        }
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        socket.shutdown().await.ok();
        String::from_utf8_lossy(&request).into_owned()
    });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = url(&format!("http://{addr}/"));
    let video = resolve(&client, &base, "1234567890123456789")
        .await
        .unwrap();
    let request = server.await.unwrap();
    let line = request.lines().next().unwrap();
    assert!(line.starts_with("GET /tweet-result?"), "{line}");
    assert!(line.contains("id=1234567890123456789"), "{line}");
    assert!(line.contains("token="), "{line}");
    assert_eq!(video.bitrate, 2_176_000);
}
