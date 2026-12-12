//! GitHub URL recognition and offline end-to-end ZIP downloads against local servers.
use super::*;
use crate::RateLimiter;
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

fn parse(s: &str) -> Option<Source> {
    page::parse(&Url::parse(s).unwrap())
}

fn tree(ns: Option<Namespace>, parts: &[&str]) -> Spec {
    Spec::Tree(ns, parts.iter().map(|s| s.to_string()).collect())
}

#[test]
fn repository_and_ref_pages_are_recognised() {
    let src = |spec| Source {
        owner: "octo-cat".into(),
        repo: "Hello.World".into(),
        spec,
    };
    for page in [
        "https://github.com/octo-cat/Hello.World",
        "https://github.com/octo-cat/Hello.World/",
        "https://github.com/octo-cat/Hello.World.git",
        "https://github.com/octo-cat/Hello.World?tab=readme#top",
        "https://www.github.com/octo-cat/Hello.World",
    ] {
        assert_eq!(parse(page), Some(src(Spec::Default)), "{page}");
    }
    assert_eq!(
        parse("https://github.com/octo-cat/Hello.World/tree/main"),
        Some(src(tree(None, &["main"])))
    );
    assert_eq!(
        parse("https://github.com/octo-cat/Hello.World/tree/feature/x/src?x=1#y"),
        Some(src(tree(None, &["feature", "x", "src"])))
    );
    assert_eq!(
        parse("https://github.com/octo-cat/Hello.World/tree/feature%2Fx"),
        Some(src(tree(None, &["feature", "x"])))
    );
    assert_eq!(
        parse("https://github.com/octo-cat/Hello.World/tree/refs/heads/a/b"),
        Some(src(tree(Some(Namespace::Heads), &["a", "b"])))
    );
    assert_eq!(
        parse("https://github.com/octo-cat/Hello.World/tree/refs/tags/v1"),
        Some(src(tree(Some(Namespace::Tags), &["v1"])))
    );
    assert_eq!(
        parse("https://github.com/octo-cat/Hello.World/releases/tag/rel/v1.0"),
        Some(src(Spec::Tag("rel/v1.0".into())))
    );
    assert_eq!(
        parse("https://github.com/octo-cat/Hello.World/releases/tag/v1.0/"),
        Some(src(Spec::Tag("v1.0".into())))
    );
}

#[test]
fn other_github_urls_are_not_taken() {
    for page in [
        "https://github.com/",
        "https://github.com/octo-cat",
        "https://github.com/topics/rust",
        "https://github.com/orgs/foo/people",
        "https://github.com/issues",
        "https://github.com/settings/profile",
        "https://github.com/marketplace/actions",
        "https://github.com/features/copilot",
        "https://github.com/codespaces",
        "https://github.com/o/r/blob/main/a.rs",
        "https://github.com/o/r/raw/main/a.rs",
        "https://github.com/o/r/issues/5",
        "https://github.com/o/r/pull/5",
        "https://github.com/o/r/commits/main",
        "https://github.com/o/r/commit/abcdef0",
        "https://github.com/o/r/releases",
        "https://github.com/o/r/releases/latest",
        "https://github.com/o/r/releases/download/v1/a.zip",
        "https://github.com/o/r/archive/main.zip",
        "https://github.com/o/r/tree",
        "https://github.com/o/r/releases/tag",
        "https://github.com/o/r/tree/a//b",
        "https://github.com/o/r/tree/a..b",
        "https://github.com/o/r/tree/refs/heads",
        "http://github.com/o/r",
        "https://gist.github.com/o/r",
        "https://api.github.com/repos/o/r",
        "https://codeload.github.com/o/r/zip/refs/heads/main",
        "https://github.com.example/o/r",
        "https://example.com/github.com/o/r",
        "https://user:pw@github.com/o/r",
        "https://token@github.com/o/r",
        "https://github.com:8443/o/r",
        "https://github.com/o/.",
        "https://github.com/o/..",
        "https://github.com/o/.git",
        "https://github.com/o%20x/r",
        "https://github.com/-o/r",
        "ftp://github.com/o/r",
    ] {
        assert_eq!(parse(page), None, "{page}");
        assert!(!matches(page), "{page}");
    }
    assert!(matches("https://github.com/o/r"));
    assert!(!matches("not a url"));
}

#[test]
fn builtin_precedence_keeps_media_first_and_other_links_out() {
    use crate::protocols::registry::find;
    use crate::task::DownloadKind::{Auto, Video};
    let id = |s: &str, k| find(s, k).map(|m| m.id());
    assert_eq!(id("https://github.com/o/r", Auto), Some("github"));
    assert_eq!(id("https://github.com/o/r/tree/main", Auto), Some("github"));
    assert_eq!(id("https://github.com/o/r", Video), Some("media"));
    assert_eq!(id("https://github.com/o/r/archive/main.zip", Auto), None);
    assert_eq!(
        id("https://github.com/o/r/blob/main/x.torrent", Auto),
        Some("torrent")
    );
}

#[test]
fn file_names_follow_the_repo_and_ref() {
    assert_eq!(file_name("repo", None), "repo.zip");
    assert_eq!(file_name("repo", Some("feature/x")), "repo-feature-x.zip");
    assert_eq!(file_name("repo", Some("v1.0")), "repo-v1.0.zip");
}

struct Request {
    line: String,
    headers: HashMap<String, String>,
}

enum Reply {
    Raw(Vec<u8>),
    /// Send these bytes, then keep the connection open.
    Stall(Vec<u8>),
}

fn response(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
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

fn zip(content: &str) -> Vec<u8> {
    [b"PK\x03\x04".as_slice(), content.as_bytes()].concat()
}

struct Server {
    base: Url,
    seen: Arc<Mutex<Vec<Request>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

impl Server {
    fn paths(&self) -> Vec<String> {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .map(|r| r.line.split_whitespace().nth(1).unwrap().to_string())
            .collect()
    }
}

async fn serve(handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let seen: Arc<Mutex<Vec<Request>>> = Default::default();
    let log = seen.clone();
    let handler = Arc::new(handler);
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
                let request = Request { line, headers };
                let reply = handler(&request);
                log.lock().unwrap().push(request);
                match reply {
                    Reply::Raw(bytes) => {
                        let _ = socket.write_all(&bytes).await;
                    }
                    Reply::Stall(bytes) => {
                        let _ = socket.write_all(&bytes).await;
                        tokio::time::sleep(Duration::from_secs(600)).await;
                    }
                }
            });
        }
    });
    Server { base, seen, handle }
}

fn path_of(r: &Request) -> String {
    r.line.split_whitespace().nth(1).unwrap().to_string()
}

fn context(cancel: CancellationToken) -> Ctx {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    Ctx {
        client: client.clone(),
        protocol_client: client,
        global: Arc::new(RateLimiter::new(0)),
        local: Arc::new(RateLimiter::new(0)),
        retries: 0,
        cancel,
        verify: false,
    }
}

struct Run {
    task: Arc<Mutex<Task>>,
    result: Result<Outcome, String>,
}

async fn run_in(
    stage: &Path,
    web: &Server,
    api: &Server,
    page: &str,
    cookie: Option<&str>,
    cancel: CancellationToken,
) -> Run {
    let task = Arc::new(Mutex::new(Task {
        url: page.into(),
        cookie: cookie.map(String::from),
        ..Default::default()
    }));
    let endpoints = Endpoints {
        web: web.base.clone(),
        api: api.base.clone(),
    };
    let result = download_with(task.clone(), context(cancel), stage, &endpoints).await;
    Run { task, result }
}

async fn run(web: &Server, api: &Server, page: &str) -> (tempfile::TempDir, Run) {
    let stage = tempfile::tempdir().unwrap();
    let run = run_in(stage.path(), web, api, page, None, CancellationToken::new()).await;
    (stage, run)
}

fn payload(stage: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(stage.join("payload"))
        .map(|d| {
            d.map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    std::fs::read(e.path()).unwrap(),
                )
            })
            .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

fn not_found() -> Reply {
    Reply::Raw(response("404 Not Found", &[], b"{}"))
}

fn refs(existing: &'static [&'static str]) -> impl Fn(&Request) -> Reply + Send + Sync {
    move |r| {
        let path = path_of(r);
        let Some(name) = path.strip_prefix("/repos/o/r/git/ref/") else {
            return not_found();
        };
        let (space, rest) = name.split_once('/').unwrap();
        let full = format!("refs/{space}/{rest}");
        if existing.contains(&full.as_str()) {
            Reply::Raw(response(
                "200 OK",
                &[("Content-Type", "application/json")],
                format!("{{\"ref\":\"{full}\"}}").as_bytes(),
            ))
        } else {
            not_found()
        }
    }
}

fn archives(r: &Request) -> Reply {
    match path_of(r).as_str() {
        "/o/r/archive/HEAD.zip" => Reply::Raw(response(
            "200 OK",
            &[("Content-Type", "application/zip")],
            &zip("head"),
        )),
        "/o/r/archive/refs/heads/feature/x.zip" => Reply::Raw(response(
            "200 OK",
            &[("Content-Type", "application/zip")],
            &zip("feature"),
        )),
        "/o/r/archive/refs/tags/v1.0.zip" => Reply::Raw(response(
            "200 OK",
            &[("Content-Type", "application/zip")],
            &zip("tag"),
        )),
        "/o/r/archive/main.zip" => Reply::Raw(response(
            "200 OK",
            &[("Content-Type", "application/zip")],
            &zip("main"),
        )),
        _ => not_found(),
    }
}

#[tokio::test]
async fn default_branch_is_fetched_without_the_api() {
    let (web, api) = (serve(archives).await, serve(|_| not_found()).await);
    for page in ["https://github.com/o/r", "https://github.com/o/r.git/"] {
        let (stage, run) = run(&web, &api, page).await;
        run.result.unwrap();
        assert_eq!(payload(stage.path()), [("r.zip".to_string(), zip("head"))]);
        assert_eq!(run.task.lock().unwrap().file_name, "r.zip");
    }
    assert!(api.paths().is_empty());
    assert_eq!(web.paths(), ["/o/r/archive/HEAD.zip"; 2]);
}

#[tokio::test]
async fn ambiguous_tree_links_resolve_the_shortest_existing_ref() {
    let web = serve(archives).await;
    let api = serve(refs(&["refs/heads/feature/x", "refs/heads/feat"])).await;
    for page in [
        "https://github.com/o/r/tree/feature/x/src/lib",
        "https://github.com/o/r/tree/feature%2Fx/src/lib",
        "https://github.com/o/r/tree/refs/heads/feature/x/src/lib",
    ] {
        let (stage, run) = run(&web, &api, page).await;
        run.result.unwrap();
        assert_eq!(
            payload(stage.path()),
            [("r-feature-x.zip".to_string(), zip("feature"))],
            "{page}"
        );
    }
    // The first link probes shortest-first: heads, then tags, for each candidate.
    assert_eq!(
        api.paths()[..3],
        [
            "/repos/o/r/git/ref/heads/feature",
            "/repos/o/r/git/ref/tags/feature",
            "/repos/o/r/git/ref/heads/feature/x",
        ]
    );
}

#[tokio::test]
async fn the_usual_link_costs_one_api_call() {
    let web = serve(archives).await;
    let api = serve(refs(&["refs/heads/main"])).await;
    let (_stage, run) = run(&web, &api, "https://github.com/o/r/tree/main/a/b/c/d/e").await;
    assert!(run.result.is_err(), "the fixture has no archive for main");
    assert_eq!(api.paths(), ["/repos/o/r/git/ref/heads/main"]);
}

#[tokio::test]
async fn head_and_abbreviated_commits_are_accepted() {
    let web = serve(|r| {
        let p = path_of(r);
        if p == "/o/r/archive/HEAD.zip" || p == "/o/r/archive/abc1234.zip" {
            Reply::Raw(response(
                "200 OK",
                &[("Content-Type", "application/zip")],
                &zip(&p),
            ))
        } else {
            not_found()
        }
    })
    .await;
    let api = serve(|_| not_found()).await;
    let (s1, r1) = run(&web, &api, "https://github.com/o/r/tree/HEAD/src/lib").await;
    r1.result.unwrap();
    assert_eq!(payload(s1.path())[0].0, "r-HEAD.zip");
    assert!(api.paths().is_empty());
    // Not a branch or tag (the API says so), so it is a commit prefix plus a path.
    let (s2, r2) = run(&web, &api, "https://github.com/o/r/tree/abc1234/src/lib").await;
    r2.result.unwrap();
    assert_eq!(payload(s2.path())[0].0, "r-abc1234.zip");
    let (s3, r3) = run(&web, &api, "https://github.com/o/r/tree/abc1234").await;
    r3.result.unwrap();
    assert_eq!(payload(s3.path())[0].0, "r-abc1234.zip");
}

#[tokio::test]
async fn a_path_after_a_short_ref_is_not_part_of_the_ref() {
    let web = serve(archives).await;
    let api = serve(refs(&["refs/heads/feature"])).await;
    let (stage, run) = run(&web, &api, "https://github.com/o/r/tree/feature/x/nope").await;
    assert!(
        run.result.is_err(),
        "feature/x/nope is not a ref and feature has no archive"
    );
    assert!(payload(stage.path()).is_empty());
}

#[tokio::test]
async fn single_segment_refs_and_commits_skip_the_api() {
    let web = serve(archives).await;
    let api = serve(|_| not_found()).await;
    let (stage, run1) = run(&web, &api, "https://github.com/o/r/tree/main").await;
    run1.result.unwrap();
    assert_eq!(
        payload(stage.path()),
        [("r-main.zip".to_string(), zip("main"))]
    );
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let (_stage, run2) = run(
        &web,
        &api,
        &format!("https://github.com/o/r/tree/{sha}/src/lib.rs"),
    )
    .await;
    // The fixture has no archive for the commit: the request must still name it.
    assert!(run2.result.unwrap_err().starts_with("github: not found"));
    assert!(web.paths().contains(&format!("/o/r/archive/{sha}.zip")));
    assert!(api.paths().is_empty());
}

#[tokio::test]
async fn release_tag_pages_download_the_tag() {
    let web = serve(archives).await;
    let api = serve(|_| not_found()).await;
    let (stage, run) = run(&web, &api, "https://github.com/o/r/releases/tag/v1.0").await;
    run.result.unwrap();
    assert_eq!(
        payload(stage.path()),
        [("r-v1.0.zip".to_string(), zip("tag"))]
    );
    assert!(api.paths().is_empty());
}

#[tokio::test]
async fn unknown_refs_and_rate_limits_have_clear_errors() {
    let web = serve(archives).await;
    let api = serve(|_| not_found()).await;
    let (_s, run1) = run(&web, &api, "https://github.com/o/r/tree/a/b/c").await;
    let error = run1.result.unwrap_err();
    assert!(
        error.starts_with("github: no branch or tag matches"),
        "{error}"
    );

    let limited = serve(|_| {
        Reply::Raw(response(
            "403 Forbidden",
            &[("x-ratelimit-remaining", "0")],
            b"{}",
        ))
    })
    .await;
    let (_s, run2) = run(&web, &limited, "https://github.com/o/r/tree/a/b/c").await;
    let error = run2.result.unwrap_err();
    assert!(error.contains("rate limit"), "{error}");
    assert!(!error.contains("127.0.0.1"));

    let throttled = serve(|_| Reply::Raw(response("429 Too Many Requests", &[], b""))).await;
    let (_s, run3) = run(&throttled, &api, "https://github.com/o/r").await;
    assert!(run3.result.unwrap_err().contains("rate limit"));

    let (_s, run4) = run(&web, &api, "https://github.com/o/r/releases/tag/missing").await;
    assert!(run4.result.unwrap_err().starts_with("github: not found"));

    let forbidden = serve(|_| Reply::Raw(response("403 Forbidden", &[], b""))).await;
    let (_s, run5) = run(&forbidden, &api, "https://github.com/o/r").await;
    assert_eq!(run5.result.unwrap_err(), "github: HTTP 403");
}

#[tokio::test]
async fn cookies_go_to_the_web_origin_only() {
    let codeload = serve(|_| {
        Reply::Raw(response(
            "200 OK",
            &[("Content-Type", "application/zip")],
            &zip("code"),
        ))
    })
    .await;
    let target = format!("{}codeload/o/r.zip", codeload.base);
    let web = serve(move |r| {
        if path_of(r) == "/o/r/archive/HEAD.zip" {
            Reply::Raw(response("302 Found", &[("Location", target.as_str())], b""))
        } else {
            not_found()
        }
    })
    .await;
    // The redirect target is neither the web nor the API origin: refused outright.
    let (_s, refused) = run(&web, &web, "https://github.com/o/r").await;
    assert_eq!(
        refused.result.unwrap_err(),
        "github: redirect to an unexpected host was refused"
    );
    // As the API origin it is allowed, but the cookie must not follow.
    let stage = tempfile::tempdir().unwrap();
    let run = run_in(
        stage.path(),
        &web,
        &codeload,
        "https://github.com/o/r",
        Some("session=secret"),
        CancellationToken::new(),
    )
    .await;
    run.result.unwrap();
    assert_eq!(payload(stage.path()), [("r.zip".to_string(), zip("code"))]);
    assert_eq!(
        web.seen
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .headers
            .get("cookie")
            .map(String::as_str),
        Some("session=secret")
    );
    assert!(
        codeload
            .seen
            .lock()
            .unwrap()
            .iter()
            .all(|r| !r.headers.contains_key("cookie"))
    );
}

#[tokio::test]
async fn html_and_truncated_responses_are_not_published() {
    let html = serve(|_| {
        Reply::Raw(response(
            "200 OK",
            &[("Content-Type", "text/html")],
            b"<html>",
        ))
    })
    .await;
    let api = serve(|_| not_found()).await;
    let (s, run1) = run(&html, &api, "https://github.com/o/r").await;
    assert!(run1.result.unwrap_err().contains("web page"));
    assert!(payload(s.path()).is_empty());
    let junk = serve(|_| Reply::Raw(response("200 OK", &[], b"not a zip at all"))).await;
    let (s, run2) = run(&junk, &api, "https://github.com/o/r").await;
    assert!(run2.result.unwrap_err().contains("not a ZIP"));
    assert!(payload(s.path()).is_empty());
}

#[tokio::test]
async fn cancel_then_retry_restarts_the_zip_cleanly() {
    let calls = Arc::new(Mutex::new(0u32));
    let counter = calls.clone();
    let web = serve(move |_| {
        let mut calls = counter.lock().unwrap();
        *calls += 1;
        if *calls == 1 {
            // No Content-Length, never finishes: like a codeload ZIP being generated.
            Reply::Stall(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\n\r\nPK\x03\x04partial"
                    .to_vec(),
            )
        } else {
            Reply::Raw(response(
                "200 OK",
                &[("Content-Type", "application/zip")],
                &zip("whole"),
            ))
        }
    })
    .await;
    let api = serve(|_| not_found()).await;
    let stage = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        stopper.cancel();
    });
    let first = run_in(
        stage.path(),
        &web,
        &api,
        "https://github.com/o/r",
        None,
        cancel,
    )
    .await;
    assert_eq!(first.result, Ok(Outcome::Cancelled));
    assert!(payload(stage.path()).is_empty());
    let second = run_in(
        stage.path(),
        &web,
        &api,
        "https://github.com/o/r",
        None,
        CancellationToken::new(),
    )
    .await;
    second.result.unwrap();
    assert_eq!(payload(stage.path()), [("r.zip".to_string(), zip("whole"))]);
    assert_eq!(
        second.task.lock().unwrap().total,
        Some(zip("whole").len() as u64)
    );
}

#[tokio::test]
async fn renamed_branch_follows_the_web_redirect() {
    let web = serve(|r| match path_of(r).as_str() {
        "/o/r/tree/master/lib/num" => Reply::Raw(response(
            "302 Found",
            &[("Location", "/o/r/tree/main/lib/num")],
            b"",
        )),
        "/o/r/tree/loop/a" => Reply::Raw(response(
            "302 Found",
            &[("Location", "/o/r/tree/loop/a")],
            b"",
        )),
        "/o/r/tree/away/a" => Reply::Raw(response(
            "302 Found",
            &[("Location", "https://example.com/o/r/tree/main/a")],
            b"",
        )),
        "/o/r/archive/refs/heads/main.zip" => Reply::Raw(response(
            "200 OK",
            &[("Content-Type", "application/zip")],
            &zip("main"),
        )),
        _ => not_found(),
    })
    .await;
    let api = serve(refs(&["refs/heads/main"])).await;
    let (stage, run1) = run(&web, &api, "https://github.com/o/r/tree/master/lib/num").await;
    run1.result.unwrap();
    assert_eq!(
        payload(stage.path()),
        [("r-main.zip".to_string(), zip("main"))]
    );
    for page in [
        "https://github.com/o/r/tree/loop/a",
        "https://github.com/o/r/tree/away/a",
        "https://github.com/o/r/tree/none/a",
    ] {
        let (_s, bad) = run(&web, &api, page).await;
        let error = bad.result.unwrap_err();
        assert!(
            error.starts_with("github: no branch or tag matches"),
            "{page}: {error}"
        );
    }
}

#[tokio::test]
async fn renamed_repository_api_redirect_is_followed_within_the_api_origin() {
    let web = serve(|r| match path_of(r).as_str() {
        "/o/r/archive/refs/heads/a/b.zip" => Reply::Raw(response(
            "200 OK",
            &[("Content-Type", "application/zip")],
            &zip("ab"),
        )),
        _ => not_found(),
    })
    .await;
    let other =
        serve(|_| Reply::Raw(response("200 OK", &[], b"{\"ref\":\"refs/heads/a/b\"}"))).await;
    let away = format!("{}repositories/9/git/ref/heads/c/d", other.base);
    let api = serve(move |r| match path_of(r).as_str() {
        "/repos/o/r/git/ref/heads/a/b" => Reply::Raw(response(
            "301 Moved Permanently",
            &[("Location", "/repositories/7/git/ref/heads/a/b")],
            b"",
        )),
        "/repositories/7/git/ref/heads/a/b" => {
            Reply::Raw(response("200 OK", &[], b"{\"ref\":\"refs/heads/a/b\"}"))
        }
        "/repos/o/r/git/ref/heads/c/d" => Reply::Raw(response(
            "301 Moved Permanently",
            &[("Location", away.as_str())],
            b"",
        )),
        _ => not_found(),
    })
    .await;
    let (stage, run1) = run(&web, &api, "https://github.com/o/r/tree/a/b/src").await;
    run1.result.unwrap();
    assert_eq!(
        payload(stage.path()),
        [("r-a-b.zip".to_string(), zip("ab"))]
    );
    // A redirect to another origin is not followed (and nothing is sent there).
    let (_s, run2) = run(&web, &api, "https://github.com/o/r/tree/c/d/src").await;
    assert_eq!(run2.result.unwrap_err(), "github: HTTP 301");
    assert!(other.paths().is_empty());
}
