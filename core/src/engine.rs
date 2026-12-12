//! Segmented downloader for a single task.
//!
//! The file is split into segments, one HTTP Range request per connection. When a
//! connection finishes its segment it "steals" work by splitting the largest
//! remaining segment in half, so slow connections never hold up the download.
mod http;
mod mirrors;
mod part;
mod prepare;
mod publish;
mod segments;
mod space;
mod worker;

#[cfg(test)]
use http::content_range;
use http::{Probe, probe, response_range, same_origin};
use mirrors::{Fail, Source};
use segments::{advance, check_tiling};
pub use segments::{claim, plan_segments};
use worker::Shared;

use crate::category::Category;
use crate::checksum;
use crate::google_drive;
use crate::limiter::RateLimiter;
use crate::task::{ConflictPolicy, Seg, Status, Task};
use crate::util;
use futures_util::StreamExt;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_RANGE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE};
use std::fs::File;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Don't create segments smaller than this.
pub const MIN_SPLIT: u64 = 256 * 1024;

#[derive(Clone)]
pub struct Ctx {
    pub client: reqwest::Client,
    /// Native adapters inspect redirects before forwarding origin-scoped credentials.
    pub protocol_client: reqwest::Client,
    pub global: Arc<RateLimiter>,
    pub local: Arc<RateLimiter>,
    pub retries: u32,
    pub cancel: CancellationToken,
    /// Look for checksum files / headers automatically after downloading.
    pub verify: bool,
}

impl Ctx {
    /// Waits until both speed limits let `n` more bytes pass, and reacts at once when either of
    /// them is changed. Drop the future to cancel.
    pub async fn pace(&self, n: u64) {
        tokio::join!(self.local.acquire(n), self.global.acquire(n));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Cancelled,
}

/// HTTP status code from an error string such as "HTTP 404 Not Found".
fn http_code(e: &str) -> Option<u16> {
    e.strip_prefix("HTTP ")?.get(..3)?.parse().ok()
}

/// 4xx responses won't fix themselves on retry, except 408 (timeout) and 429 (rate limit).
fn permanent(code: u16) -> bool {
    (400..500).contains(&code) && code != 408 && code != 429
}

const COOKIE_HINT: &str =
    " — login cookies are not kept after a restart; add the download again from the browser";

/// Adds a hint to a 401/403 when the login cookie used before a restart is gone (cookies are never persisted).
fn with_cookie_hint(err: String, lost_cookie: bool) -> String {
    if lost_cookie && matches!(http_code(&err), Some(401 | 403)) {
        format!("{err}{COOKIE_HINT}")
    } else {
        err
    }
}

fn err_str(e: reqwest::Error) -> String {
    // The URL (query strings may carry tokens) must not skew error classification.
    let e = e.without_url();
    let mut s = e.to_string();
    let mut src = std::error::Error::source(&e);
    while let Some(c) = src {
        s = format!("{s}: {c}");
        src = c.source();
    }
    s
}

async fn probe_retry(
    ctx: &Ctx,
    url: &str,
    referer: Option<&str>,
    cookie: Option<&str>,
    authorization: Option<&str>,
    headers: &[(String, String)],
    user_agent: Option<&str>,
) -> Result<Probe, String> {
    // Custom headers need a client that does not follow redirects by itself.
    let client = if headers.is_empty() {
        &ctx.client
    } else {
        &ctx.protocol_client
    };
    let mut attempt = 0;
    loop {
        let r = tokio::select! {
            r = probe(client, url, referer, cookie, authorization, headers, user_agent) => r,
            _ = ctx.cancel.cancelled() => return Err(String::new()),
        };
        match r {
            Ok(p) => return Ok(p),
            Err(e)
                if attempt >= ctx.retries
                    || http_code(&e).is_some_and(permanent)
                    || e.starts_with("Google Drive:") =>
            {
                return Err(e);
            }
            Err(_) => {
                attempt += 1;
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(500u64 << attempt.min(6))) => {},
                    _ = ctx.cancel.cancelled() => return Err(String::new()),
                }
            }
        }
    }
}

/// Download (or resume) `task`, then verify it. Segment progress is updated in place
/// so the caller can persist it at any time. Does not change `task.status` except to
/// `Verifying`. On a checksum mismatch the file is downloaded again once.
pub async fn run(task: Arc<Mutex<Task>>, ctx: Ctx) -> Result<Outcome, String> {
    {
        let t = task.lock().unwrap();
        util::validate_source(&t.url)?;
    }
    let external = {
        let t = task.lock().unwrap();
        crate::protocols::handles(&t.url, t.kind)
    };
    if external {
        return crate::protocols::run(task, ctx).await;
    }
    // Under Overwrite the new file is published beside the old one; it only replaces it once verified.
    let mut wanted: Option<String> = None;
    loop {
        let (outcome, want) = run_once(task.clone(), ctx.clone()).await?;
        if outcome == Outcome::Cancelled {
            return Ok(Outcome::Cancelled);
        }
        wanted = want.or(wanted);
        match crate::verify::verify_task(&task, &ctx).await {
            Ok(()) => {
                if let Some(name) = wanted {
                    replace_existing(&task, &name);
                }
                return Ok(Outcome::Completed);
            }
            Err(e) => {
                let mut t = task.lock().unwrap();
                if t.verify_retried {
                    return Err(e);
                }
                // We only have a whole-file hash, so we can't tell which part is bad:
                // download everything again once.
                t.verify_retried = true;
                let _ = std::fs::remove_file(t.final_path());
                t.segments.clear();
                t.total = None;
                t.status = Status::Downloading;
            }
        }
    }
}

/// Move the verified download onto `name`, replacing the old file (Overwrite policy).
fn replace_existing(task: &Arc<Mutex<Task>>, name: &str) {
    let mut t = task.lock().unwrap();
    let target = t.dir.join(name);
    if target.is_dir() {
        return;
    }
    if std::fs::rename(t.final_path(), &target).is_ok() {
        t.file_name = name.to_string();
        t.category = Category::from_name(name);
        t.append_log("HTTP output replaced the existing file");
    }
}

/// One transfer, from the primary URL or, when it fails, from a mirror. The second value is the
/// wanted name when an existing file is to be overwritten once verified.
async fn run_once(task: Arc<Mutex<Task>>, ctx: Ctx) -> Result<(Outcome, Option<String>), String> {
    mirrors::run_sources(&task, &ctx).await
}

/// One transfer from one source. `wanted` is the name an existing file is to be replaced at; it
/// is kept across sources, since the first source may pick the name and a mirror finish the file.
/// A mirror is refused (before the task changes) when it cannot
/// continue the task as it stands; see `mirrors::accepts`.
async fn run_source(
    task: &Arc<Mutex<Task>>,
    ctx: &Ctx,
    src: &Source,
    wanted: &mut Option<String>,
) -> Result<Outcome, Fail> {
    let url = &src.url;
    let p = match probe_retry(
        ctx,
        url,
        src.referer.as_deref(),
        src.cookie.as_deref(),
        src.authorization.as_deref(),
        &src.headers,
        src.user_agent.as_deref(),
    )
    .await
    {
        Ok(p) => p,
        Err(_) if ctx.cancel.is_cancelled() => return Ok(Outcome::Cancelled),
        Err(e) => return Err(Fail::Source(e)),
    };
    // The probe follows redirects (reqwest drops Cookie on cross-origin hops), but the workers add the cookie
    // by hand to `p.url`. Only keep it when the redirect target is the same origin as the task URL.
    let cookie = match src.cookie.clone() {
        Some(_) if !same_origin(url, &p.url) => {
            if src.mirror.is_none() {
                eprintln!("login cookie not sent: the download was redirected to another origin");
            }
            None
        }
        c => c,
    };
    let authorization = src
        .authorization
        .clone()
        .filter(|_| same_origin(url, &p.url));
    let headers = if same_origin(url, &p.url) {
        src.headers.clone()
    } else {
        Vec::new()
    };

    let (part, conns) = prepare::prepare(task, src, &p, wanted)?;
    // Held until this function returns, or its future is dropped: other downloads count the space.
    let (file, _space) = part::open(task, &part, conns)?;

    let sh = Arc::new(Shared {
        task: task.clone(),
        file,
        url: p.url.clone(),
        drive_download: p.drive_download,
        range: p.range,
        // If-Range uses this source's own validator.
        etag: p.etag.clone(),
        referer: src.referer.clone(),
        cookie,
        authorization,
        headers,
        user_agent: src.user_agent.clone(),
        ctx: ctx.clone(),
    });
    let last_err = worker::transfer(sh, conns).await;
    if ctx.cancel.is_cancelled() {
        task.lock()
            .unwrap()
            .append_log("HTTP transfer stopped; partial data retained");
        return Ok(Outcome::Cancelled);
    }
    publish::publish(task, src, &p, &part, wanted, last_err).await?;
    Ok(Outcome::Completed)
}

#[cfg(test)]
mod tests;
