use super::*;

fn target_of(s: &str) -> Option<Target> {
    target(&Url::parse(s).unwrap())
}

#[test]
fn item_urls_are_recognised() {
    let path = |s: &str| target_of(s).map(|t| t.path);
    for host in [
        "facebook.com",
        "www.facebook.com",
        "m.facebook.com",
        "mbasic.facebook.com",
        "web.facebook.com",
    ] {
        assert_eq!(
            path(&format!("https://{host}/reel/1234567890")).as_deref(),
            Some("/reel/1234567890"),
            "{host}"
        );
        assert_eq!(
            path(&format!("https://{host}/watch?v=987654321")).as_deref(),
            Some("/watch/?v=987654321")
        );
        assert_eq!(
            path(&format!("https://{host}/watch/?v=987654321&t=3")).as_deref(),
            Some("/watch/?v=987654321")
        );
        assert_eq!(
            path(&format!("https://{host}/some.user/videos/555")).as_deref(),
            Some("/some.user/videos/555")
        );
        assert_eq!(
            path(&format!("https://{host}/share/r/AbC_1-x/?mibextid=1")).as_deref(),
            Some("/share/r/AbC_1-x/")
        );
    }
    let short = target_of("https://fb.watch/aBc-De_1/").unwrap();
    assert!(short.short);
    assert_eq!(short.path, "/aBc-De_1/");
    assert_eq!(
        target_of("https://www.facebook.com/reel/42/")
            .unwrap()
            .fallback,
        "facebook_reel_42"
    );
    assert_eq!(
        target_of("https://www.facebook.com/share/r/AbC/")
            .unwrap()
            .fallback,
        "facebook_reel_AbC"
    );
    assert_eq!(
        target_of("https://www.facebook.com/watch/?v=7")
            .unwrap()
            .fallback,
        "facebook_video_7"
    );
}

#[test]
fn other_urls_are_not_taken() {
    for s in [
        "https://www.facebook.com/",
        "https://www.facebook.com/someone",
        "https://www.facebook.com/reel/",
        "https://www.facebook.com/reel/abc",
        "https://www.facebook.com/watch",
        "https://www.facebook.com/watch?v=abc",
        "https://www.facebook.com/watch/live/?v=1",
        "https://www.facebook.com/someone/videos",
        "https://www.facebook.com/someone/videos/abc",
        "https://www.facebook.com/someone/photos/1",
        "https://www.facebook.com/groups/1/posts/2",
        "https://www.facebook.com/share/p/abc",
        "https://example.com/reel/123",
        "https://facebook.com.example/reel/123",
        "https://notfacebook.com/reel/123",
        "https://fb.watch/",
        "https://fb.watch/a/b",
        "https://user@www.facebook.com/reel/1",
        "https://www.facebook.com:8443/reel/1",
        "ftp://www.facebook.com/reel/1",
    ] {
        assert_eq!(target_of(s), None, "{s}");
    }
}

#[test]
fn hd_url_is_preferred_and_json_escapes_are_undone() {
    let html = r#"<html><script type="application/json">{"a":{"playable_url":"https:\/\/video.xx.fbcdn.net\/sd.mp4?x=1&y=2","playable_url_quality_hd":null,"browser_native_hd_url":"https:\/\/video.xx.fbcdn.net\/hd.mp4?oh=a&oe=b","browser_native_sd_url":"https:\/\/video.xx.fbcdn.net\/sd.mp4?x=1&y=2"}}</script></html>"#;
    let page = parse_page(html);
    assert_eq!(
        page.media,
        [
            (
                Quality::Hd,
                "https://video.xx.fbcdn.net/hd.mp4?oh=a&oe=b".to_string()
            ),
            (
                Quality::Sd,
                "https://video.xx.fbcdn.net/sd.mp4?x=1&y=2".to_string()
            ),
        ]
    );
}

#[test]
fn titles_come_from_metadata() {
    let page = |head: &str| parse_page(&format!("<html><head>{head}</head></html>")).title;
    assert_eq!(
        page(r#"<meta content="Tom &amp; Jerry &#39;best&#39; | Facebook" property="og:title">"#)
            .as_deref(),
        Some("Tom & Jerry 'best'")
    );
    assert_eq!(
        page(r#"<meta property="og:title" content="A reel">"#).as_deref(),
        Some("A reel")
    );
    assert_eq!(
        page("<title>Plain title</title>").as_deref(),
        Some("Plain title")
    );
    assert_eq!(
        page(r#"<meta property="og:title" content="Facebook">"#),
        None
    );
    assert_eq!(page("<title>Log in to Facebook</title>"), None);
    assert_eq!(page(""), None);
}

#[test]
fn only_https_cdn_hosts_are_trusted() {
    let url = |s: &str| Url::parse(s).unwrap();
    assert!(is_cdn(
        &url("https://video.fcdn1-1.fna.fbcdn.net/v/t42.mp4"),
        None
    ));
    assert!(is_cdn(&url("https://scontent.xx.fbcdn.net/v.mp4"), None));
    for bad in [
        "http://video.xx.fbcdn.net/a.mp4",
        "https://fbcdn.net.evil.example/a.mp4",
        "https://evilfbcdn.net/a.mp4",
        "https://www.facebook.com/a.mp4",
        "https://video.xx.fbcdn.net:8443/a.mp4",
        "https://u@video.xx.fbcdn.net/a.mp4",
    ] {
        assert!(!is_cdn(&url(bad), None), "{bad}");
    }
    assert!(is_page_host(&url("https://m.facebook.com/reel/1")));
    assert!(!is_page_host(&url("https://facebook.com.evil.example/")));
    assert!(!is_page_host(&url("http://www.facebook.com/")));
    assert!(is_login_wall(&url(
        "https://www.facebook.com/login/?next=x"
    )));
}

#[test]
fn leading_statistics_are_dropped_from_titles() {
    let page = |t: &str| parse_page(&format!("<meta property=\"og:title\" content=\"{t}\">")).title;
    assert_eq!(
        page("2.8M views · 1.3K reactions | How to share with just friends").as_deref(),
        Some("How to share with just friends")
    );
    assert_eq!(
        page("12 views · 3 reactions | A | Page Name").as_deref(),
        Some("A | Page Name")
    );
    assert_eq!(
        page("1,204 views | Short | Facebook").as_deref(),
        Some("Short")
    );
    assert_eq!(page("2.8M views · 1.3K reactions"), None);
    // Genuine titles survive.
    assert_eq!(
        page("Top 10 | best views of 2024").as_deref(),
        Some("Top 10 | best views of 2024")
    );
    assert_eq!(
        page("100 views of the city | Page").as_deref(),
        Some("100 views of the city | Page")
    );
    assert_eq!(
        page("Views · reactions | x").as_deref(),
        Some("Views · reactions | x")
    );
}

#[test]
fn media_urls_are_tied_to_the_linked_video() {
    let script =
        |body: &str| format!("<html><script type=\"application/json\">{body}</script></html>");
    let target = r#"{"media":{"__typename":"Video","id":"111","delivery":{"browser_native_sd_url":"https:\/\/v.fbcdn.net\/target-sd.mp4"}}}"#;
    let other = r#"{"media":{"id":"222","delivery":{"browser_native_hd_url":"https:\/\/v.fbcdn.net\/other-hd.mp4","browser_native_sd_url":"https:\/\/v.fbcdn.net\/other-sd.mp4"}}}"#;
    for html in [
        script(&format!("[{target},{other}]")),
        script(&format!("[{other},{target}]")),
    ] {
        let page = parse_page(&html);
        let picked = candidates(&page, Some("111")).unwrap();
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].1, "https://v.fbcdn.net/target-sd.mp4");
    }
    // Several videos and none is the linked one: refuse instead of guessing.
    let page = parse_page(&script(&format!("[{other}]")));
    assert!(
        candidates(&page, Some("111"))
            .unwrap_err()
            .contains("refusing to guess")
    );
    // One video and no id on the page may stay as it is.
    let bare = parse_page(&script(
        r#"{"a":{"browser_native_sd_url":"https:\/\/v.fbcdn.net\/s.mp4","browser_native_hd_url":"https:\/\/v.fbcdn.net\/h.mp4"}}"#,
    ));
    let picked = candidates(&bare, Some("111")).unwrap();
    assert_eq!(picked[0].1, "https://v.fbcdn.net/h.mp4");
    // Without a known id, entries of one object are one video; of different ones, not.
    let page = parse_page(&script(&format!("[{target},{other}]")));
    assert!(candidates(&page, None).is_err());
    let page = parse_page(&script(target));
    assert_eq!(candidates(&page, None).unwrap().len(), 1);
}

#[test]
fn canonical_id_comes_from_og_url() {
    let page = parse_page(
        r#"<meta property="og:url" content="https://www.facebook.com/reel/10153231379946729/" />"#,
    );
    assert_eq!(page.canonical_id.as_deref(), Some("10153231379946729"));
}
