//! Offline X post downloads: variant order, retries and fallback.
use super::*;

const STATUS: &str = "https://x.com/someone/status/1234567890123456789";

#[tokio::test]
async fn x_post_video_is_downloaded_and_named() {
    let server = server().await;
    let clip = [&[0, 0, 0, 12][..], b"ftypmp42", &[0; 4], b"x video bytes"].concat();
    let tweet = json!({
        "__typename": "Tweet",
        "text": "Hello world https://t.co/abc",
        "mediaDetails": [{
            "type": "video",
            "video_info": { "variants": [
                { "content_type": "video/mp4", "bitrate": 832000, "url": server.url("/x.mp4") },
            ]},
        }],
    });
    server.route("/tweet-result", tweet.to_string(), 0);
    server.route("/x.mp4", clip.clone(), 0);
    let run = start(
        &server,
        "https://x.com/someone/status/1234567890123456789",
        DownloadKind::Auto,
    )
    .await;
    run.result.as_ref().unwrap();
    assert_eq!(run.payload(), [("Hello world.mp4".to_string(), clip)]);
    // Set by the adapter before publication, so the list shows the title while
    // downloading instead of the URL's last segment.
    let task = run.task.lock().unwrap();
    assert_eq!(task.file_name, "Hello world.mp4");
    assert_eq!(task.category, crate::category::Category::Video);
    drop(task);
    let seen = server.seen.lock().unwrap();
    assert!(
        seen[0]
            .0
            .starts_with("GET /tweet-result?id=1234567890123456789")
    );
}

/// A post whose variants are `/vid/1920x1080/top.mp4`, `/vid/1280x720/mid.mp4` and
/// the playlist `/pl/list.m3u8`, best first.
fn x_variants_tweet(server: &Server) -> Value {
    json!({
        "__typename": "Tweet",
        "text": "Fallback",
        "card": {"binding_values": {"unified_card": {"type": "STRING", "string_value": json!({
            "media_entities": {"13_1": {"type": "video", "video_info": {"variants": [
                {"content_type": "application/x-mpegURL", "url": server.url("/pl/list.m3u8")},
                {"content_type": "video/mp4", "bitrate": 2176000,
                 "url": server.url("/vid/1280x720/mid.mp4")},
                {"content_type": "video/mp4", "bitrate": 10368000,
                 "url": server.url("/vid/1920x1080/top.mp4")},
            ]}}}
        }).to_string()}}},
    })
}

#[tokio::test]
async fn x_falls_back_to_the_next_variant_when_one_fails() {
    let server = server().await;
    let clip = [&[0, 0, 0, 12][..], b"ftypmp42", &[0; 4], b"720p bytes"].concat();
    server.route("/tweet-result", x_variants_tweet(&server).to_string(), 0);
    // `/vid/1920x1080/top.mp4` is not routed: the server answers 404.
    server.route("/vid/1280x720/mid.mp4", clip.clone(), 0);
    let run = start(
        &server,
        "https://x.com/someone/status/1234567890123456789",
        DownloadKind::Auto,
    )
    .await;
    run.result.as_ref().unwrap();
    assert_eq!(run.payload(), [("Fallback.mp4".to_string(), clip)]);
    assert!(log_has(
        &run,
        "X: 1080p failed (media HTTP 404 Not Found); trying 720p"
    ));
    let seen: Vec<String> = server
        .seen
        .lock()
        .unwrap()
        .iter()
        .map(|s| s.0.clone())
        .collect();
    assert!(
        seen[1].starts_with("GET /vid/1920x1080/top.mp4 "),
        "{seen:?}"
    );
    assert!(
        seen[2].starts_with("GET /vid/1280x720/mid.mp4 "),
        "{seen:?}"
    );
    assert_eq!(seen.len(), 3, "the playlist is not requested: {seen:?}");
}

#[tokio::test]
async fn x_reports_the_last_error_when_every_variant_fails() {
    let server = server().await;
    server.route("/tweet-result", x_variants_tweet(&server).to_string(), 0);
    // Not media: the 720p variant answers with plain text, the playlist is missing.
    server.route("/vid/1280x720/mid.mp4", "not a video", 0);
    let run = start(
        &server,
        "https://x.com/someone/status/1234567890123456789",
        DownloadKind::Auto,
    )
    .await;
    assert_eq!(run_error(&run), "media HTTP 404 Not Found");
    assert!(log_has(
        &run,
        "X: 1080p failed (media HTTP 404 Not Found); trying 720p"
    ));
    assert!(log_has(
        &run,
        "X: 720p failed (response is not a recognized media container); trying HLS"
    ));
    assert!(run.payload().is_empty());
    assert_eq!(server.seen.lock().unwrap().len(), 4);
}

fn seen_paths(server: &Server) -> Vec<String> {
    let seen = server.seen.lock().unwrap();
    seen.iter()
        .map(|s| s.0.split(['?', ' ']).nth(1).unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn x_retries_a_transient_failure_on_the_same_variant() {
    let server = server().await;
    let clip = [&[0, 0, 0, 12][..], b"ftypmp42", &[0; 4], b"1080p bytes"].concat();
    server.route("/tweet-result", x_variants_tweet(&server).to_string(), 0);
    // The first request of the 1080p variant fails with HTTP 500.
    server.route("/vid/1920x1080/top.mp4", clip.clone(), 1);
    server.route("/vid/1280x720/mid.mp4", b"unused".to_vec(), 0);
    let run = start(&server, STATUS, DownloadKind::Auto).await;
    run.result.as_ref().unwrap();
    assert_eq!(run.payload(), [("Fallback.mp4".to_string(), clip)]);
    assert!(log_has(&run, "X: 1080p failed (media HTTP 500"));
    assert!(log_has(&run, "; retrying (1/2)"));
    assert!(!log_has(&run, "; trying 720p"));
    assert_eq!(
        seen_paths(&server),
        [
            "/tweet-result",
            "/vid/1920x1080/top.mp4",
            "/vid/1920x1080/top.mp4"
        ]
    );
}

#[tokio::test]
async fn x_falls_back_when_a_transient_failure_persists() {
    let server = server().await;
    let clip = [&[0, 0, 0, 12][..], b"ftypmp42", &[0; 4], b"720p bytes"].concat();
    server.route("/tweet-result", x_variants_tweet(&server).to_string(), 0);
    server.route("/vid/1920x1080/top.mp4", b"never served".to_vec(), 10);
    server.route("/vid/1280x720/mid.mp4", clip.clone(), 0);
    let run = start(&server, STATUS, DownloadKind::Auto).await;
    run.result.as_ref().unwrap();
    assert_eq!(run.payload(), [("Fallback.mp4".to_string(), clip)]);
    assert!(log_has(&run, "; retrying (1/2)"));
    assert!(log_has(&run, "; retrying (2/2)"));
    assert!(log_has(&run, "X: 1080p failed (media HTTP 500"));
    assert!(log_has(&run, "; trying 720p"));
    let top = "/vid/1920x1080/top.mp4";
    assert_eq!(
        seen_paths(&server),
        ["/tweet-result", top, top, top, "/vid/1280x720/mid.mp4"]
    );
}

#[tokio::test]
async fn x_stops_at_a_local_error_without_trying_the_next_variant() {
    let server = server().await;
    let clip = [&[0, 0, 0, 12][..], b"ftypmp42", &[0; 4], b"1080p bytes"].concat();
    server.route("/tweet-result", x_variants_tweet(&server).to_string(), 0);
    server.route("/vid/1920x1080/top.mp4", clip, 0);
    server.route("/vid/1280x720/mid.mp4", b"unused".to_vec(), 0);
    // A directory where the finished file goes: publishing fails locally.
    let stage = tempfile::tempdir().unwrap();
    let blocker = stage.path().join("payload").join("Fallback.mp4");
    std::fs::create_dir_all(&blocker).unwrap();
    std::fs::write(blocker.join("keep"), b"x").unwrap();
    let task = Task {
        url: STATUS.into(),
        ..Default::default()
    };
    let run = start_in(&server, task, stage).await;
    assert!(
        run_error(&run).starts_with("cannot complete staged media"),
        "{}",
        run_error(&run)
    );
    assert!(!log_has(&run, "; trying"));
    assert!(!log_has(&run, "; retrying"));
    assert_eq!(
        seen_paths(&server),
        ["/tweet-result", "/vid/1920x1080/top.mp4"]
    );
}

#[test]
fn x_failures_are_classified_by_their_exact_messages() {
    use super::super::{Failure, media_failure};
    for (error, class) in [
        ("media HTTP 500 Internal Server Error", Failure::Transient),
        ("media HTTP 503 Service Unavailable", Failure::Transient),
        (
            "media request failed: connection refused",
            Failure::Transient,
        ),
        (
            "media body: error decoding response body",
            Failure::Transient,
        ),
        (
            "media response ended before its Content-Length",
            Failure::Transient,
        ),
        ("media HTTP 403 Forbidden", Failure::Media),
        ("media HTTP 404 Not Found", Failure::Media),
        (
            "response is not a recognized media container",
            Failure::Media,
        ),
        ("media exceeds ten redirects", Failure::Media),
        ("media completion cancelled", Failure::Local),
        (
            "not enough disk space: need 2 GB, 1 GB free",
            Failure::Local,
        ),
        ("file exists: C:\\x\\a.mp4", Failure::Local),
        (
            "cannot complete staged media: access denied",
            Failure::Local,
        ),
        ("Access is denied. (os error 5)", Failure::Local),
    ] {
        assert_eq!(media_failure(error), class, "{error}");
    }
    // The "media body:" prefix keeps the error class of the network error it wraps.
    assert_eq!(
        crate::util::error_code("media body: connection closed before message completed"),
        crate::util::error_code("connection closed before message completed")
    );
}

#[tokio::test]
async fn site_title_does_not_replace_a_chosen_name() {
    let server = server().await;
    let clip = [&[0, 0, 0, 12][..], b"ftypmp42", &[0; 4], b"x video bytes"].concat();
    let tweet = json!({
        "__typename": "Tweet",
        "text": "Hello world",
        "mediaDetails": [{
            "type": "video",
            "video_info": { "variants": [
                { "content_type": "video/mp4", "bitrate": 832000, "url": server.url("/x.mp4") },
            ]},
        }],
    });
    server.route("/tweet-result", tweet.to_string(), 0);
    server.route("/x.mp4", clip, 0);
    let run = start_task(
        &server,
        Task {
            url: "https://x.com/someone/status/1234567890123456789/video/1".into(),
            file_name: "mine.mp4".into(),
            suggested_name: Some("mine.mp4".into()),
            ..Default::default()
        },
    )
    .await;
    run.result.as_ref().unwrap();
    assert_eq!(run.task.lock().unwrap().file_name, "mine.mp4");
}
