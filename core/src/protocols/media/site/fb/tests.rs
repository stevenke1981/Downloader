//! Offline Facebook downloads against a local server standing in for the page and CDN.
use super::super::super::download_with;
use super::super::Sites;
use crate::RateLimiter;
use crate::engine::Ctx;
use crate::task::{DownloadKind, Task};
use reqwest::Url;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

type Headers = HashMap<String, String>;
type Seen = Vec<(String, Headers)>;

struct Server {
    base: Url,
    seen: Arc<Mutex<Seen>>,
    handle: tokio::task::JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

fn http(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\n");
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    let mut out = out.into_bytes();
    out.extend_from_slice(body);
    out
}

async fn serve(handler: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let seen: Arc<Mutex<Seen>> = Default::default();
    let (log, handler) = (seen.clone(), Arc::new(handler));
    let handle = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (log, handler) = (log.clone(), handler.clone());
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") {
                    if socket.read_exact(&mut byte).await.is_err() {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8(head).unwrap();
                let mut lines = head.lines();
                let line = lines.next().unwrap().to_string();
                let headers = lines
                    .filter_map(|l| l.split_once(": "))
                    .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
                    .collect();
                let path = line.split_whitespace().nth(1).unwrap().to_string();
                log.lock().unwrap().push((path.clone(), headers));
                let _ = socket.write_all(&handler(&path)).await;
            });
        }
    });
    Server { base, seen, handle }
}

fn clip() -> Vec<u8> {
    [&[0, 0, 0, 12][..], b"ftypmp42", &[0; 4], b"facebook bytes"].concat()
}

fn page(head: &str, body: &str) -> Vec<u8> {
    http(
        "200 OK",
        &[("Content-Type", "text/html")],
        format!("<html><head>{head}</head><body>{body}</body></html>").as_bytes(),
    )
}

fn embedded(hd: Option<&str>, sd: Option<&str>) -> String {
    let key = |name: &str, value: Option<&str>| match value {
        Some(v) => format!(
            "\"{name}\":{}",
            serde_json::to_string(v).unwrap().replace('/', "\\/")
        ),
        None => format!("\"{name}\":null"),
    };
    format!(
        "<script type=\"application/json\">{{{},{}}}</script>",
        key("browser_native_hd_url", hd),
        key("browser_native_sd_url", sd)
    )
}

struct Run {
    stage: tempfile::TempDir,
    task: Arc<Mutex<Task>>,
    result: Result<crate::engine::Outcome, String>,
}

impl Run {
    fn payload(&self) -> Vec<(String, Vec<u8>)> {
        std::fs::read_dir(self.stage.path().join("payload"))
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    std::fs::read(e.path()).unwrap(),
                )
            })
            .collect()
    }
}

async fn start(server: &Server, url: &str, cookie: Option<&str>) -> Run {
    start_split(server, server, url, cookie).await
}

async fn start_split(server: &Server, watch: &Server, url: &str, cookie: Option<&str>) -> Run {
    let stage = tempfile::tempdir().unwrap();
    let task = Arc::new(Mutex::new(Task {
        url: url.into(),
        kind: DownloadKind::Auto,
        cookie: cookie.map(String::from),
        ..Default::default()
    }));
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let ctx = Ctx {
        client: client.clone(),
        protocol_client: client,
        global: Arc::new(RateLimiter::new(0)),
        local: Arc::new(RateLimiter::new(0)),
        retries: 0,
        cancel: CancellationToken::new(),
        verify: false,
    };
    let sites = Sites {
        facebook: server.base.clone(),
        fb_watch: watch.base.clone(),
        ..Default::default()
    };
    let result = download_with(task.clone(), ctx, stage.path(), &sites).await;
    Run {
        stage,
        task,
        result,
    }
}

#[tokio::test]
async fn reel_downloads_the_hd_mp4_named_after_the_title() {
    let seen_clip = clip();
    let listener_base = Arc::new(Mutex::new(String::new()));
    let (b, c) = (listener_base.clone(), seen_clip.clone());
    let server = serve(move |path| {
        let base = b.lock().unwrap().clone();
        match path.split('?').next().unwrap() {
            "/reel/123" => page(
                r#"<meta property="og:title" content="Fun &amp; games | Facebook">"#,
                &embedded(
                    Some(&format!("{base}hd.mp4")),
                    Some(&format!("{base}sd.mp4")),
                ),
            ),
            "/hd.mp4" => http("200 OK", &[], &c),
            "/sd.mp4" => http("200 OK", &[], b"sd"),
            _ => http("404 Not Found", &[], b""),
        }
    })
    .await;
    *listener_base.lock().unwrap() = server.base.to_string();
    let run = start(&server, "https://m.facebook.com/reel/123?s=x#y", None).await;
    run.result.as_ref().unwrap();
    assert_eq!(run.payload(), [("Fun & games.mp4".to_string(), seen_clip)]);
    assert_eq!(run.task.lock().unwrap().file_name, "Fun & games.mp4");
    let seen = server.seen.lock().unwrap();
    assert_eq!(seen[0].0, "/reel/123");
    assert!(seen[0].1["user-agent"].contains("Chrome"));
}

#[tokio::test]
async fn sd_is_used_without_hd_and_the_fallback_name_applies() {
    let base = Arc::new(Mutex::new(String::new()));
    let (b, c) = (base.clone(), clip());
    let server = serve(move |path| {
        let base = b.lock().unwrap().clone();
        match path.split('?').next().unwrap() {
            "/watch/" => page("", &embedded(None, Some(&format!("{base}sd.mp4")))),
            "/sd.mp4" => http("200 OK", &[], &c),
            _ => http("404 Not Found", &[], b""),
        }
    })
    .await;
    *base.lock().unwrap() = server.base.to_string();
    let run = start(&server, "https://www.facebook.com/watch?v=777", None).await;
    run.result.as_ref().unwrap();
    assert_eq!(run.payload()[0].0, "facebook_video_777.mp4");
    assert_eq!(server.seen.lock().unwrap()[0].0, "/watch/?v=777");
}

#[tokio::test]
async fn short_links_follow_redirects_on_facebook_only() {
    let base = Arc::new(Mutex::new(String::new()));
    let (b, c) = (base.clone(), clip());
    let server = serve(move |path| {
        let base = b.lock().unwrap().clone();
        match path.split('?').next().unwrap() {
            "/AbC/" => http("302 Found", &[("Location", "/reel/9")], b""),
            "/reel/9" => page("", &embedded(Some(&format!("{base}hd.mp4")), None)),
            "/hd.mp4" => http("200 OK", &[], &c),
            _ => http("404 Not Found", &[], b""),
        }
    })
    .await;
    *base.lock().unwrap() = server.base.to_string();
    let run = start(&server, "https://fb.watch/AbC/", None).await;
    run.result.as_ref().unwrap();
    assert_eq!(run.payload()[0].0, "facebook_reel_AbC.mp4");

    let evil = serve(|_| http("302 Found", &[("Location", "https://evil.example/x")], b"")).await;
    let run = start(&evil, "https://fb.watch/AbC/", Some("c_user=1")).await;
    assert_eq!(
        run.result.unwrap_err(),
        "facebook: redirect to another site was refused"
    );
}

#[tokio::test]
async fn non_cdn_media_urls_are_refused() {
    let server = serve(|_| {
        page(
            "",
            &embedded(
                Some("https://evil.example/hd.mp4"),
                Some("http://video.fbcdn.net/sd.mp4"),
            ),
        )
    })
    .await;
    let run = start(&server, "https://www.facebook.com/reel/5", None).await;
    assert_eq!(
        run.result.as_ref().unwrap_err(),
        "facebook: the video is not served from Facebook's CDN over https"
    );
    assert!(run.payload().is_empty());
}

#[tokio::test]
async fn private_items_report_a_login_error_and_cookies_stay_on_the_page_request() {
    let login = serve(|_| {
        page(
            "<title>Log in to Facebook</title>",
            "<form id=\"login_form\"></form>",
        )
    })
    .await;
    let run = start(&login, "https://www.facebook.com/reel/6", None).await;
    let error = run.result.unwrap_err();
    assert!(
        error.starts_with("facebook: unauthorized: this video is private or needs a login"),
        "{error}"
    );
    assert_eq!(crate::util::error_code(&error), "auth");

    let wall = serve(|_| {
        http(
            "302 Found",
            &[("Location", "/login/?next=%2Freel%2F6")],
            b"",
        )
    })
    .await;
    let error = start(&wall, "https://www.facebook.com/reel/6", None)
        .await
        .result
        .unwrap_err();
    assert!(error.contains("private or needs a login"));

    let denied = serve(|_| http("403 Forbidden", &[], b"")).await;
    assert!(
        start(&denied, "https://www.facebook.com/reel/6", None)
            .await
            .result
            .unwrap_err()
            .contains("needs a login")
    );

    let missing = serve(|_| http("404 Not Found", &[], b"")).await;
    assert!(
        start(&missing, "https://www.facebook.com/reel/6", None)
            .await
            .result
            .unwrap_err()
            .starts_with("facebook: video not found")
    );

    // With a cookie the page serves the video; the CDN request carries no cookie.
    let base = Arc::new(Mutex::new(String::new()));
    let (b, c) = (base.clone(), clip());
    let server = serve(move |path| {
        let base = b.lock().unwrap().clone();
        match path {
            "/reel/6" => page("", &embedded(Some(&format!("{base}other/hd.mp4")), None)),
            "/other/hd.mp4" => http("200 OK", &[], &c),
            _ => http("404 Not Found", &[], b""),
        }
    })
    .await;
    *base.lock().unwrap() = server.base.to_string();
    let run = start(
        &server,
        "https://www.facebook.com/reel/6",
        Some("c_user=1; xs=secret"),
    )
    .await;
    run.result.as_ref().unwrap();
    let seen = server.seen.lock().unwrap();
    assert_eq!(
        seen[0].1.get("cookie").map(String::as_str),
        Some("c_user=1; xs=secret")
    );
    assert_eq!(seen[1].0, "/other/hd.mp4");
    assert!(seen[1..].iter().all(|(_, h)| !h.contains_key("cookie")));
}

#[test]
fn production_endpoints_are_facebook() {
    let sites = Sites::default();
    assert_eq!(sites.facebook.as_str(), "https://www.facebook.com/");
    assert_eq!(sites.fb_watch.as_str(), "https://fb.watch/");
}

#[tokio::test]
async fn short_link_cookies_stay_on_the_short_link_host() {
    let base = Arc::new(Mutex::new(String::new()));
    let (b, c) = (base.clone(), clip());
    let web = serve(move |path| {
        let base = b.lock().unwrap().clone();
        match path {
            "/reel/9" => page("", &embedded(Some(&format!("{base}hd.mp4")), None)),
            "/hd.mp4" => http("200 OK", &[], &c),
            _ => http("404 Not Found", &[], b""),
        }
    })
    .await;
    *base.lock().unwrap() = web.base.to_string();
    let target = format!("{}reel/9", web.base);
    let watch = serve(move |_| http("302 Found", &[("Location", target.as_str())], b"")).await;
    let run = start_split(&web, &watch, "https://fb.watch/AbC/", Some("c_user=1")).await;
    run.result.as_ref().unwrap();
    assert_eq!(
        watch.seen.lock().unwrap()[0]
            .1
            .get("cookie")
            .map(String::as_str),
        Some("c_user=1")
    );
    assert!(
        web.seen
            .lock()
            .unwrap()
            .iter()
            .all(|(_, h)| !h.contains_key("cookie"))
    );
}

#[test]
fn cookie_scope_follows_the_task_site() {
    let sites = Sites::default();
    let url = |s: &str| Url::parse(s).unwrap();
    for (short, target, allowed) in [
        (true, "https://fb.watch/AbC/", true),
        (true, "https://www.facebook.com/reel/1", false),
        (true, "http://fb.watch/AbC/", false),
        (false, "https://www.facebook.com/reel/1", true),
        (false, "https://m.facebook.com/reel/1", true),
        (false, "https://fb.watch/AbC/", false),
        (false, "http://www.facebook.com/reel/1", false),
        (false, "https://facebook.com.evil.example/", false),
    ] {
        assert_eq!(
            super::cookie_allowed(short, &url(target), &sites),
            allowed,
            "{short} {target}"
        );
    }
}

#[tokio::test]
async fn a_recommended_video_is_not_downloaded_in_place_of_the_linked_one() {
    let base = Arc::new(Mutex::new(String::new()));
    let (b, c) = (base.clone(), clip());
    let server = serve(move |path| {
        let base = b.lock().unwrap().clone();
        match path {
            "/reel/111" => {
                let json = format!(
                    r#"[{{"media":{{"id":"111","d":{{"browser_native_sd_url":"{base}sd.mp4"}}}}}},{{"media":{{"id":"222","d":{{"browser_native_hd_url":"{base}other-hd.mp4"}}}}}}]"#
                )
                .replace('/', "\\/");
                page("", &format!("<script type=\"application/json\">{json}</script>"))
            }
            "/sd.mp4" => http("200 OK", &[], &c),
            _ => http("404 Not Found", &[], b"wrong video"),
        }
    })
    .await;
    *base.lock().unwrap() = server.base.to_string();
    let run = start(&server, "https://www.facebook.com/reel/111", None).await;
    run.result.as_ref().unwrap();
    assert_eq!(run.payload()[0].1, clip());
    assert!(
        server
            .seen
            .lock()
            .unwrap()
            .iter()
            .all(|(p, _)| p != "/other-hd.mp4")
    );
}
