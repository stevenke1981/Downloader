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

fn labels(video: &XVideo) -> Vec<&str> {
    video.variants.iter().map(|v| v.label.as_str()).collect()
}

#[test]
fn pick_chooses_highest_bitrate_mp4() {
    let video = pick(&fixture_tweet()).unwrap();
    let best = &video.variants[0];
    assert_eq!(best.bitrate, 2_176_000);
    assert!(best.url.as_str().contains("720x1280/b.mp4"));
    assert_eq!(video.title.as_deref(), Some("Look at this"));
}

#[test]
fn pick_lists_every_variant_best_first_with_the_playlist_last() {
    let video = pick(&fixture_tweet()).unwrap();
    // Vertical sizes are labelled by their shorter side.
    assert_eq!(labels(&video), ["720p", "480p", "320p", "HLS"]);
    let bitrates: Vec<u64> = video.variants.iter().map(|v| v.bitrate).collect();
    assert_eq!(bitrates, [2_176_000, 832_000, 320_000, 0]);
    assert!(video.variants[3].url.as_str().ends_with("playlist.m3u8"));
}

#[test]
fn variants_without_a_size_or_bitrate_are_ordered_last() {
    let json = json!({
        "text": "t",
        "mediaDetails": [{"video_info": {"variants": [
            {"content_type": "video/mp4", "url": "https://video.twimg.com/a/plain.mp4"},
            {"bitrate": 632000, "content_type": "video/mp4",
             "url": "https://video.twimg.com/a/other.mp4"},
            {"bitrate": 950000, "content_type": "video/mp4",
             "url": "https://video.twimg.com/a/vid/1080x1920/v.mp4"}
        ]}}]
    });
    let video = pick(&json).unwrap();
    assert_eq!(labels(&video), ["1080p", "632 kbit/s", "mp4"]);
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
    assert_eq!(video.variants.len(), 1);
    assert_eq!(video.variants[0].bitrate, 0);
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
    assert!(video.variants[0].url.as_str().ends_with("/inner.mp4"));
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
    assert_eq!(video.variants.len(), 1);
    assert_eq!(
        video.variants[0].url.as_str(),
        "https://video.twimg.com/1/pl/playlist.m3u8"
    );
    assert_eq!(video.variants[0].bitrate, 0);
    assert_eq!(video.variants[0].label, "HLS");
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
                {"bitrate": 7, "content_type": "video/mp4", "url": "http://video.twimg.com/v.mp4"},
                {"bitrate": 6, "content_type": "video/mp4", "url": "https://u@video.twimg.com/v.mp4"},
                {"bitrate": 5, "content_type": "video/mp4",
                 "url": "https://u:p@video.twimg.com/v.mp4"},
                {"bitrate": 4, "content_type": "video/mp4",
                 "url": "https://video.twimg.com:8443/v.mp4"}
            ]}
        }]
    });
    assert_eq!(pick(&json).unwrap_err(), "x: tweet has no video");
}

#[test]
fn trusted_url_rules() {
    let base = url("http://127.0.0.1:8080/");
    for (raw, trusted) in [
        ("https://video.twimg.com/v.mp4", true),
        ("https://twimg.com/v.mp4", true),
        // The default port is the same URL.
        ("https://video.twimg.com:443/v.mp4", true),
        ("https://video.twimg.com:8443/v.mp4", false),
        ("https://u@video.twimg.com/v.mp4", false),
        ("https://:p@video.twimg.com/v.mp4", false),
        ("http://video.twimg.com/v.mp4", false),
        ("https://video.twimg.com.evil.com/v.mp4", false),
        ("http://127.0.0.1:8080/v.mp4", true),
        ("http://u@127.0.0.1:8080/v.mp4", false),
        ("http://127.0.0.1:8081/v.mp4", false),
    ] {
        assert_eq!(trusted_url(raw, Some(&base)).is_some(), trusted, "{raw}");
    }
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
    assert_eq!(video.variants[0].bitrate, 2_176_000);
}

/// A promoted post as the syndication endpoint returns it (trimmed from a real
/// response): no `mediaDetails`, the video only in the unified card, whose JSON is a
/// string.
fn card_tweet() -> Value {
    let card = json!({
        "type": "video_website",
        "component_objects": {
            "details_1": {"type": "details", "data": {
                "subtitle": {"content": "hyper3d.ai", "is_rtl": false},
                "destination": "browser_with_docked_media_1"
            }},
            "media_1": {"type": "media", "data": {
                "id": "13_2119791624872189952",
                "destination": "browser_with_docked_media_1"
            }}
        },
        "components": ["media_1", "details_1"],
        "media_entities": {
            "13_2119791624872189952": {
                "id_str": "2119791624872189952",
                "media_url_https": "https://pbs.twimg.com/amplify_video_thumb/2119791624872189952/img/leFYYIHMJZOvq_e4.jpg",
                "type": "video",
                "original_info": {"width": 1920, "height": 1080},
                "video_info": {
                    "aspect_ratio": [16, 9],
                    "duration_millis": 26333,
                    "variants": [
                        {"bitrate": 256000, "content_type": "video/mp4",
                         "url": "https://video.twimg.com/amplify_video/2119791624872189952/vid/avc1/480x270/Af0ADz5sIGuvLR6X.mp4"},
                        {"bitrate": 10368000, "content_type": "video/mp4",
                         "url": "https://video.twimg.com/amplify_video/2119791624872189952/vid/avc1/1920x1080/U5lmsRTulgqwPWGk.mp4"},
                        {"content_type": "application/x-mpegURL",
                         "url": "https://video.twimg.com/amplify_video/2119791624872189952/pl/yWwQUSWk2YyJCYKL.m3u8?v=cfc"},
                        {"bitrate": 832000, "content_type": "video/mp4",
                         "url": "https://video.twimg.com/amplify_video/2119791624872189952/vid/avc1/640x360/tpLC0Pqs-5QkOjyr.mp4"},
                        {"bitrate": 2176000, "content_type": "video/mp4",
                         "url": "https://video.twimg.com/amplify_video/2119791624872189952/vid/avc1/1280x720/xr0U3XQ7kITyzwNm.mp4"}
                    ]
                },
                "media_key": "13_2119791624872189952"
            }
        }
    });
    json!({
        "__typename": "Tweet",
        "text": "\u{1F680} Introducing HYPER3D Rigging.\n\nRigging, now prompt-editable.",
        "user": {"screen_name": "DeemosTech"},
        "card": {
            "name": "unified_card",
            "url": "card://2120192212990566403",
            "binding_values": {
                "unified_card": {"type": "STRING", "string_value": card.to_string()},
                "card_url": {"scribe_key": "card_url", "type": "STRING",
                             "string_value": "https://twitter.com"}
            }
        }
    })
}

#[test]
fn pick_finds_the_video_of_a_promoted_posts_unified_card() {
    let video = pick(&card_tweet()).unwrap();
    assert_eq!(labels(&video), ["1080p", "720p", "360p", "270p", "HLS"]);
    let best = &video.variants[0];
    assert_eq!(best.bitrate, 10_368_000);
    assert!(
        best.url
            .as_str()
            .ends_with("/1920x1080/U5lmsRTulgqwPWGk.mp4")
    );
    assert!(video.variants[4].url.as_str().ends_with(".m3u8?v=cfc"));
    assert_eq!(
        video.title.as_deref(),
        Some("\u{1F680} Introducing HYPER3D Rigging.")
    );
}

/// Replace the card JSON string of `tweet`.
fn with_card(mut tweet: Value, card: Value) -> Value {
    tweet["card"]["binding_values"]["unified_card"]["string_value"] = card;
    tweet
}

fn card_json(tweet: &Value) -> Value {
    let raw = tweet["card"]["binding_values"]["unified_card"]["string_value"]
        .as_str()
        .unwrap();
    serde_json::from_str(raw).unwrap()
}

#[test]
fn card_media_follow_the_components_order() {
    let mut card = card_json(&card_tweet());
    let video = |name: &str| {
        json!({"type": "video", "video_info": {"variants": [
            {"bitrate": 1, "content_type": "video/mp4",
             "url": format!("https://video.twimg.com/{name}.mp4")}
        ]}})
    };
    // Map order would pick `13_1`; the only media component names `13_2`.
    card["media_entities"] = json!({"13_1": video("first"), "13_2": video("second")});
    card["component_objects"]["media_1"]["data"]["id"] = json!("13_2");
    let tweet = with_card(card_tweet(), card.to_string().into());
    let video = pick(&tweet).unwrap();
    assert!(video.variants[0].url.as_str().ends_with("/second.mp4"));
    // Without a media component, map order applies.
    card["components"] = json!(["details_1"]);
    let tweet = with_card(card_tweet(), card.to_string().into());
    assert!(
        pick(&tweet).unwrap().variants[0]
            .url
            .as_str()
            .ends_with("/first.mp4")
    );
}

#[test]
fn media_details_come_before_the_card_and_the_quoted_tweet() {
    let mut tweet = card_tweet();
    tweet["mediaDetails"] = fixture_tweet()["mediaDetails"].clone();
    tweet["quoted_tweet"] = fixture_tweet();
    let video = pick(&tweet).unwrap();
    assert_eq!(video.variants[0].bitrate, 2_176_000);
    // The tweet's own card comes before the quoted tweet's media.
    tweet.as_object_mut().unwrap().remove("mediaDetails");
    let video = pick(&tweet).unwrap();
    assert_eq!(video.variants[0].label, "1080p");
}

#[test]
fn pick_finds_the_card_of_a_quoted_tweet() {
    let json = json!({
        "__typename": "Tweet",
        "text": "Look at this ad",
        "mediaDetails": [{"type": "photo"}],
        "quoted_tweet": card_tweet()
    });
    let video = pick(&json).unwrap();
    assert_eq!(video.variants[0].label, "1080p");
    assert_eq!(
        video.title.as_deref(),
        Some("\u{1F680} Introducing HYPER3D Rigging.")
    );
}

#[test]
fn card_rejects_untrusted_hosts_and_schemes() {
    let mut card = card_json(&card_tweet());
    card["media_entities"]["13_2119791624872189952"]["video_info"]["variants"] = json!([
        {"bitrate": 9, "content_type": "video/mp4", "url": "https://example.com/1920x1080/v.mp4"},
        {"bitrate": 8, "content_type": "video/mp4", "url": "https://eviltwimg.com/v.mp4"},
        {"bitrate": 7, "content_type": "video/mp4", "url": "http://video.twimg.com/v.mp4"},
        {"bitrate": 6, "content_type": "video/mp4", "url": "https://u:p@video.twimg.com/v.mp4"},
        {"bitrate": 5, "content_type": "video/mp4", "url": "https://video.twimg.com:8443/v.mp4"},
        {"content_type": "application/x-mpegURL", "url": "https://example.com/p.m3u8"},
        {"content_type": "application/x-mpegURL", "url": "https://u@video.twimg.com/p.m3u8"}
    ]);
    let tweet = with_card(card_tweet(), card.to_string().into());
    assert_eq!(pick(&tweet).unwrap_err(), "x: tweet has no video");
}

#[test]
fn an_invalid_card_means_no_video() {
    for card in [
        json!("{not json"),
        json!(""),
        json!(42),
        json!("[]"),
        json!("{\"media_entities\": []}"),
        json!("{\"media_entities\": {\"k\": {\"type\": \"photo\"}}, \"components\": 5}"),
    ] {
        let tweet = with_card(card_tweet(), card.clone());
        assert_eq!(pick(&tweet).unwrap_err(), "x: tweet has no video", "{card}");
    }
}
