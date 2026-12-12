//! GitHub source ZIPs: a repository, branch, tag, commit or release-tag page becomes the
//! ZIP of that source tree, fetched from GitHub's public archive endpoint.
//!
//! A `/tree/a/b/c` link may be the ref `a` plus a path, or the ref `a/b/c`; it is
//! resolved with GitHub's public REST API (`git/ref`). The ZIP is streamed from the
//! web origin or its `codeload.github.com` redirect into the private state folder and
//! renamed into the payload only when complete, so a cancelled or failed attempt never
//! publishes anything and the next attempt starts from scratch (codeload ZIPs are
//! generated on the fly: no length, no ranges).
use crate::engine::{Ctx, Outcome};
use crate::task::{Seg, Task};
use crate::util;
use page::{Namespace, Source, Spec};
use reqwest::{Response, StatusCode, Url};
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

mod page;

const WEB: &str = "https://github.com/";
const API: &str = "https://api.github.com/";
const CODELOAD: &str = "codeload.github.com";
const API_LIMIT: usize = 1 << 20;
const MAX_REDIRECTS: usize = 5;
const MAX_RETRIES: u32 = 3;
const AGENT: &str = "downloader";

/// Whether `source` is a page this module turns into a ZIP.
pub(crate) fn matches(source: &str) -> bool {
    Url::parse(source).is_ok_and(|u| page::parse(&u).is_some())
}

/// Web and API origins. Production uses [`Default`]; tests point them at a local server.
pub(crate) struct Endpoints {
    pub web: Url,
    pub api: Url,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            web: Url::parse(WEB).expect("static URL"),
            api: Url::parse(API).expect("static URL"),
        }
    }
}

/// The archive to fetch: its name part and the ref segments after `/archive/`.
#[derive(Debug, PartialEq, Eq)]
struct Archive {
    /// Path after `archive/`, without `.zip`, e.g. `HEAD` or `refs/tags/v1.0`.
    reference: String,
    /// Ref shown in the file name; `None` for the default branch.
    label: Option<String>,
}

pub(crate) async fn download(
    task: Arc<Mutex<Task>>,
    ctx: Ctx,
    stage: &Path,
) -> Result<Outcome, String> {
    download_with(task, ctx, stage, &Endpoints::default()).await
}

async fn download_with(
    task: Arc<Mutex<Task>>,
    ctx: Ctx,
    stage: &Path,
    endpoints: &Endpoints,
) -> Result<Outcome, String> {
    let snapshot = task.lock().unwrap().clone();
    let source = Url::parse(&snapshot.url)
        .ok()
        .and_then(|u| page::parse(&u))
        .ok_or("invalid GitHub URL")?;
    {
        let mut task = task.lock().unwrap();
        task.resumable = false;
        task.total = None;
        task.segments = vec![Seg::new(0, u64::MAX)];
        task.error = None;
    }
    let work = async {
        let state = stage.join("state");
        let payload = stage.join("payload");
        for dir in [&state, &payload] {
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(|e| e.to_string())?;
        }
        let (source, archive) = resolve_following(&ctx, endpoints, source).await?;
        let name = file_name(&source.repo, archive.label.as_deref());
        {
            let mut task = task.lock().unwrap();
            task.append_log(format!(
                "GitHub source ZIP of {}/{}",
                source.owner, source.repo
            ));
            if task
                .suggested_name
                .as_deref()
                .is_none_or(|n| util::sanitize(n).is_empty())
            {
                task.file_name = name.clone();
                task.category = crate::category::Category::from_name(&name);
            }
        }
        let target = archive_url(&endpoints.web, &source, &archive.reference)?;
        let part = state.join("source.part");
        let mut attempt = 0;
        loop {
            match fetch(&task, &ctx, endpoints, &snapshot, &target, &part).await {
                Ok(()) => break,
                Err(e) if e.retry && attempt < ctx.retries.min(MAX_RETRIES) => {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(500 * u64::from(attempt))).await;
                }
                Err(e) => return Err(e.message),
            }
        }
        if ctx.cancel.is_cancelled() {
            return Err("GitHub download cancelled".into());
        }
        // Synchronous rename: a cancelled future cannot leave a half-moved file.
        std::fs::rename(&part, payload.join(&name))
            .map_err(|e| format!("cannot complete staged GitHub ZIP: {e}"))?;
        Ok(Outcome::Completed)
    };
    tokio::select! { biased;
        _ = ctx.cancel.cancelled() => {
            task.lock().unwrap().append_log("GitHub download stopped; the next attempt restarts the ZIP");
            Ok(Outcome::Cancelled)
        }
        result = work => result,
    }
}

/// `REPO.zip`, or `REPO-REF.zip` with slashes in the ref replaced.
fn file_name(repo: &str, label: Option<&str>) -> String {
    let stem = match label {
        Some(label) => format!("{repo}-{}", label.replace('/', "-")),
        None => repo.to_string(),
    };
    let sanitized = util::sanitize(&stem);
    let stem = if sanitized.is_empty() {
        "github".to_string()
    } else {
        sanitized
    };
    format!("{stem}.zip")
}

fn archive_url(web: &Url, source: &Source, reference: &str) -> Result<Url, String> {
    let mut url = web.clone();
    {
        let mut path = url.path_segments_mut().map_err(|_| "invalid GitHub URL")?;
        path.pop_if_empty()
            .push(&source.owner)
            .push(&source.repo)
            .push("archive");
        let mut parts = reference.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_some() {
                path.push(part);
            } else {
                path.push(&format!("{part}.zip"));
            }
        }
    }
    Ok(url)
}

const NO_MATCH: &str =
    "github: no branch or tag matches this link (or the repository is private or does not exist)";

/// [`resolve`], and when no ref matches, once or twice more at the page GitHub itself
/// redirects the link to (a renamed branch or repository).
async fn resolve_following(
    ctx: &Ctx,
    endpoints: &Endpoints,
    mut source: Source,
) -> Result<(Source, Archive), String> {
    for _ in 0..3 {
        if let Some(archive) = resolve(ctx, endpoints, &source).await? {
            return Ok((source, archive));
        }
        match renamed(ctx, endpoints, &source).await? {
            Some(next) if next != source => source = next,
            _ => break,
        }
    }
    Err(NO_MATCH.into())
}

/// Ask the web origin for the `/tree/...` page without following redirects; a redirect
/// to another page of the web origin that [`page::parse`] accepts is the renamed link.
async fn renamed(
    ctx: &Ctx,
    endpoints: &Endpoints,
    source: &Source,
) -> Result<Option<Source>, String> {
    let Spec::Tree(namespace, parts) = &source.spec else {
        return Ok(None);
    };
    let mut url = endpoints.web.clone();
    {
        let mut path = url.path_segments_mut().map_err(|_| "invalid GitHub URL")?;
        path.pop_if_empty()
            .extend([source.owner.as_str(), source.repo.as_str(), "tree"]);
        if let Some(ns) = namespace {
            path.extend(ns.prefix().split('/').filter(|p| !p.is_empty()));
        }
        path.extend(parts);
    }
    let response = ctx
        .protocol_client
        .get(url.clone())
        .timeout(Duration::from_secs(30))
        .header(reqwest::header::USER_AGENT, AGENT)
        .send()
        .await
        .map_err(|e| format!("github: request failed: {}", super::sites::request_error(e)))?;
    if !response.status().is_redirection() {
        return Ok(None);
    }
    let Some(next) = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|l| url.join(l).ok())
    else {
        return Ok(None);
    };
    if next.origin() != endpoints.web.origin() {
        return Ok(None);
    }
    // Parse as the public page; the web origin may be a local test server.
    let Ok(public) = Url::parse(&format!("{WEB}{}", next.path().trim_start_matches('/'))) else {
        return Ok(None);
    };
    Ok(page::parse(&public))
}

/// `None`: the link names no branch or tag.
async fn resolve(
    ctx: &Ctx,
    endpoints: &Endpoints,
    source: &Source,
) -> Result<Option<Archive>, String> {
    let found = |reference: String, label: Option<String>| Some(Archive { reference, label });
    Ok(match &source.spec {
        Spec::Default => found("HEAD".into(), None),
        Spec::Tag(tag) => found(format!("refs/tags/{tag}"), Some(tag.clone())),
        Spec::Tree(namespace, parts) => {
            let whole = parts.join("/");
            let single = parts.len() == 1;
            let hex = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit());
            // A full commit id, or HEAD, is never a branch name to look up.
            let sha = namespace.is_none() && parts[0].len() == 40 && hex(&parts[0]);
            let head = namespace.is_none() && parts[0] == "HEAD";
            if single || sha || head {
                // Nothing to disambiguate: the archive endpoint resolves branch, tag or
                // commit by itself.
                let reference = match namespace {
                    Some(ns) => format!("{}{}", ns.prefix(), parts[0]),
                    None => parts[0].clone(),
                };
                let label = if sha || head { parts[0].clone() } else { whole };
                return Ok(found(reference, Some(label)));
            }
            if let Some((full, name)) =
                shortest_ref(ctx, endpoints, source, *namespace, parts).await?
            {
                return Ok(found(full, Some(name)));
            }
            // An abbreviated commit id followed by a path.
            let abbreviated =
                namespace.is_none() && (7..40).contains(&parts[0].len()) && hex(&parts[0]);
            abbreviated.then(|| Archive {
                reference: parts[0].clone(),
                label: Some(parts[0].clone()),
            })
        }
    })
}

/// The shortest leading part list that is an existing branch or tag; the rest is a path.
/// Git cannot have both `main` and `main/a` as branches, so the usual link costs one
/// call (two when the name is a tag) of the 60 anonymous API calls per hour.
async fn shortest_ref(
    ctx: &Ctx,
    endpoints: &Endpoints,
    source: &Source,
    namespace: Option<Namespace>,
    parts: &[String],
) -> Result<Option<(String, String)>, String> {
    let spaces: &[Namespace] = match namespace {
        Some(Namespace::Heads) => &[Namespace::Heads],
        Some(Namespace::Tags) => &[Namespace::Tags],
        None => &[Namespace::Heads, Namespace::Tags],
    };
    for count in 1..=parts.len() {
        let name = parts[..count].join("/");
        for space in spaces {
            let full = format!("{}{name}", space.prefix());
            if ref_exists(ctx, endpoints, source, &full).await? {
                return Ok(Some((full, name)));
            }
        }
    }
    Ok(None)
}

async fn ref_exists(
    ctx: &Ctx,
    endpoints: &Endpoints,
    source: &Source,
    full: &str,
) -> Result<bool, String> {
    let mut url = endpoints.api.clone();
    {
        let mut path = url.path_segments_mut().map_err(|_| "invalid GitHub URL")?;
        path.pop_if_empty().extend([
            "repos",
            source.owner.as_str(),
            source.repo.as_str(),
            "git",
            "ref",
        ]);
        // `git/ref/` takes the ref without its leading `refs/`.
        path.extend(full.trim_start_matches("refs/").split('/'));
    }
    let mut hops = 0;
    let mut response = loop {
        let response = ctx
            .protocol_client
            .get(url.clone())
            .timeout(Duration::from_secs(30))
            .header(reqwest::header::USER_AGENT, AGENT)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|e| format!("github: request failed: {}", super::sites::request_error(e)))?;
        // A renamed or moved repository answers 301 with its new API path.
        if response.status().is_redirection() && hops < MAX_REDIRECTS {
            let next = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|l| url.join(l).ok())
                .filter(|n| n.origin() == endpoints.api.origin());
            if let Some(next) = next {
                url = next;
                hops += 1;
                continue;
            }
        }
        break response;
    };
    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return Ok(false);
    }
    if let Some(error) = status_error(&response) {
        return Err(error);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("github: read failed: {}", super::sites::request_error(e)))?
    {
        if body.len() + chunk.len() > API_LIMIT {
            return Err("github: API response too large".into());
        }
        body.extend_from_slice(&chunk);
    }
    let json: Value =
        serde_json::from_slice(&body).map_err(|e| format!("github: invalid API response: {e}"))?;
    // An exact match is an object; some servers answer with prefix matches in a list.
    let exact = |v: &Value| v.get("ref").and_then(Value::as_str) == Some(full);
    Ok(match &json {
        Value::Array(list) => list.iter().any(exact),
        other => exact(other),
    })
}

/// Rate limiting and other failures as one stable message; `None` for success.
fn status_error(response: &Response) -> Option<String> {
    let status = response.status();
    if status.is_success() {
        return None;
    }
    let headers = response.headers();
    let exhausted = headers
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok())
        == Some("0")
        || headers.contains_key(reqwest::header::RETRY_AFTER);
    if status == StatusCode::TOO_MANY_REQUESTS || (status == StatusCode::FORBIDDEN && exhausted) {
        return Some("github: rate limit exceeded; wait and try again later".into());
    }
    if status == StatusCode::NOT_FOUND {
        return Some(
            "github: not found (the repository, ref or release may be private or missing)".into(),
        );
    }
    Some(format!("github: HTTP {}", status.as_u16()))
}

struct Failure {
    message: String,
    retry: bool,
}

fn fatal(message: impl Into<String>) -> Failure {
    Failure {
        message: message.into(),
        retry: false,
    }
}

fn transient(message: impl Into<String>) -> Failure {
    Failure {
        message: message.into(),
        retry: true,
    }
}

fn allowed(endpoints: &Endpoints, url: &Url) -> bool {
    let origin = url.origin();
    origin == endpoints.web.origin()
        || origin == endpoints.api.origin()
        || (url.scheme() == "https" && url.host_str() == Some(CODELOAD) && url.port().is_none())
}

/// Follow redirects by hand: the user's cookie and authorization go to the web origin
/// only, never to codeload or any other host.
async fn open(
    ctx: &Ctx,
    endpoints: &Endpoints,
    snapshot: &Task,
    start: &Url,
) -> Result<Response, Failure> {
    let mut target = start.clone();
    for _ in 0..=MAX_REDIRECTS {
        let mut request = ctx
            .protocol_client
            .get(target.clone())
            .header(reqwest::header::USER_AGENT, AGENT);
        if target.origin() == endpoints.web.origin() {
            if let Some(cookie) = &snapshot.cookie {
                request = request.header(reqwest::header::COOKIE, cookie);
            }
            if let Some(auth) = &snapshot.authorization {
                request = request.header(reqwest::header::AUTHORIZATION, auth);
            }
        }
        let response = request.send().await.map_err(|e| {
            transient(format!(
                "github: request failed: {}",
                super::sites::request_error(e)
            ))
        })?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| fatal("github: redirect has no valid Location"))?;
            target = target
                .join(location)
                .map_err(|_| fatal("github: invalid redirect"))?;
            if !allowed(endpoints, &target)
                || !target.username().is_empty()
                || target.password().is_some()
            {
                return Err(fatal("github: redirect to an unexpected host was refused"));
            }
            continue;
        }
        if let Some(message) = status_error(&response) {
            let retry = response.status().is_server_error();
            return Err(Failure { message, retry });
        }
        return Ok(response);
    }
    Err(fatal("github: too many redirects"))
}

/// One complete attempt: the whole ZIP into `part`, replacing anything left before.
async fn fetch(
    task: &Arc<Mutex<Task>>,
    ctx: &Ctx,
    endpoints: &Endpoints,
    snapshot: &Task,
    target: &Url,
    part: &Path,
) -> Result<(), Failure> {
    let mut response = open(ctx, endpoints, snapshot, target).await?;
    if response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.to_ascii_lowercase().contains("text/html"))
    {
        return Err(fatal(
            "github: the archive request returned a web page, not a ZIP",
        ));
    }
    let expected = response.content_length();
    {
        let mut task = task.lock().unwrap();
        task.total = expected;
        task.segments = vec![Seg::new(0, expected.unwrap_or(u64::MAX))];
    }
    let mut file = tokio::fs::File::create(part)
        .await
        .map_err(|e| fatal(format!("cannot create staged GitHub ZIP: {e}")))?;
    let mut written = 0u64;
    let mut head = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| {
        transient(format!(
            "github: download failed: {}",
            super::sites::request_error(e)
        ))
    })? {
        ctx.pace(chunk.len() as u64).await;
        if head.len() < 4 {
            head.extend_from_slice(&chunk[..chunk.len().min(4 - head.len())]);
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| fatal(e.to_string()))?;
        written += chunk.len() as u64;
        task.lock().unwrap().segments[0].pos = written;
    }
    file.flush().await.map_err(|e| fatal(e.to_string()))?;
    file.sync_all().await.map_err(|e| fatal(e.to_string()))?;
    drop(file);
    if expected.is_some_and(|n| n != written) {
        return Err(transient(
            "github: download ended before its Content-Length",
        ));
    }
    if !(head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06")) {
        return Err(fatal("github: the response is not a ZIP archive"));
    }
    let mut task = task.lock().unwrap();
    task.total = Some(written);
    task.segments = vec![Seg {
        start: 0,
        pos: written,
        end: written,
        busy: false,
    }];
    Ok(())
}

#[cfg(test)]
mod tests;
