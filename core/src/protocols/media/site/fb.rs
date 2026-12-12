//! Facebook Reels and videos: read the public page, take the progressive MP4 from its
//! embedded JSON and hand it to the plain HTTP transfer.
use super::{Sites, Transfer};
use crate::protocols::sites::facebook::{self, Quality, Target};
use reqwest::{StatusCode, Url};
use std::time::Duration;

const PAGE_LIMIT: usize = 16 << 20;
const MAX_HOPS: usize = 6;
/// Facebook serves its JSON-bearing page to desktop browsers.
const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";
const LOGIN: &str = "facebook: unauthorized: this video is private or needs a login; supply a logged-in facebook.com cookie";

/// Where the task's cookie may go. It belongs to the task URL's site: a facebook.com
/// task sends it to Facebook hosts, an fb.watch task only to fb.watch; always over
/// https (the local test origins excepted).
fn cookie_allowed(short_task: bool, target: &Url, sites: &Sites) -> bool {
    let https =
        target.scheme() == "https" && target.port().is_none() && target.username().is_empty();
    let host = target.host_str().unwrap_or_default().to_ascii_lowercase();
    if short_task {
        (https && host == "fb.watch") || target.origin() == sites.fb_watch.origin()
    } else {
        (https && (host == "facebook.com" || host.ends_with(".facebook.com")))
            || target.origin() == sites.facebook.origin()
    }
}

impl Transfer {
    pub(super) async fn facebook(&self, target: &Target, sites: &Sites) -> Result<(), String> {
        // Media requests need the same browser identity as the page request.
        *self.user_agent.lock().unwrap() = Some(AGENT.into());
        let base = if target.short {
            &sites.fb_watch
        } else {
            &sites.facebook
        };
        let page_url = base
            .join(&target.path)
            .map_err(|_| "facebook: invalid page URL")?;
        let (html, fin) = self.facebook_page(page_url, sites).await?;
        if facebook::is_login_wall(&fin) {
            return Err(LOGIN.into());
        }
        let page = facebook::parse_page(&html);
        let mut untrusted = false;
        let mut chosen = None;
        // Numeric id of the linked video: the link itself, else where it led, else the page.
        let id = [
            Some(target.id.clone()),
            facebook::target(&fin).map(|t| t.id),
            page.canonical_id.clone(),
        ]
        .into_iter()
        .flatten()
        .find(|id| id.bytes().all(|b| b.is_ascii_digit()));
        for (quality, raw) in facebook::candidates(&page, id.as_deref())? {
            match Url::parse(raw) {
                Ok(url) if facebook::is_cdn(&url, Some(&sites.facebook)) => {
                    chosen = Some((*quality, url));
                    break;
                }
                _ => untrusted = true,
            }
        }
        let Some((quality, url)) = chosen else {
            return Err(if untrusted {
                "facebook: the video is not served from Facebook's CDN over https".into()
            } else if html.contains("login_form") || html.contains("/login/?next=") {
                LOGIN.into()
            } else {
                "facebook: no playable video found on the page (it may be private, removed or DRM protected)".into()
            });
        };
        let title = page.title.unwrap_or_else(|| target.fallback.clone());
        self.name(Some(&title));
        self.log(&format!(
            "Facebook video resolved ({})",
            if quality == Quality::Hd { "HD" } else { "SD" }
        ));
        self.http(url).await
    }

    /// Fetch the page, following redirects by hand: the cookie goes to Facebook's own
    /// hosts only, and a redirect off Facebook is refused.
    async fn facebook_page(&self, start: Url, sites: &Sites) -> Result<(String, Url), String> {
        let trusted = |url: &Url| {
            facebook::is_page_host(url)
                || url.origin() == sites.facebook.origin()
                || url.origin() == sites.fb_watch.origin()
        };
        let short_task = Url::parse(&self.snapshot.url).is_ok_and(|u| {
            u.host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case("fb.watch"))
        });
        let mut target = start;
        for _ in 0..MAX_HOPS {
            let mut request = self
                .ctx
                .protocol_client
                .get(target.clone())
                .timeout(Duration::from_secs(30))
                .header(reqwest::header::USER_AGENT, AGENT)
                .header(reqwest::header::ACCEPT, "text/html,application/xhtml+xml")
                .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9");
            if let Some(cookie) = self
                .snapshot
                .cookie
                .as_ref()
                .filter(|_| cookie_allowed(short_task, &target, sites))
            {
                request = request.header(reqwest::header::COOKIE, cookie);
            }
            let mut response = request
                .send()
                .await
                .map_err(|e| format!("facebook: request failed: {}", super::super::net(e)))?;
            let status = response.status();
            if status.is_redirection() {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or("facebook: redirect has no valid Location")?;
                let next = target
                    .join(location)
                    .map_err(|_| "facebook: invalid redirect")?;
                if !trusted(&next) {
                    return Err("facebook: redirect to another site was refused".into());
                }
                if facebook::is_login_wall(&next) {
                    return Err(LOGIN.into());
                }
                target = next;
                continue;
            }
            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                return Err(LOGIN.into());
            }
            if status == StatusCode::NOT_FOUND {
                return Err("facebook: video not found (it may be private or removed)".into());
            }
            if !status.is_success() {
                return Err(format!("facebook: HTTP {}", status.as_u16()));
            }
            if response
                .content_length()
                .is_some_and(|n| n > PAGE_LIMIT as u64)
            {
                return Err("facebook: page is too large".into());
            }
            let mut body = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|e| format!("facebook: read failed: {}", super::super::net(e)))?
            {
                self.limit(chunk.len()).await;
                if body.len() + chunk.len() > PAGE_LIMIT {
                    return Err("facebook: page is too large".into());
                }
                body.extend_from_slice(&chunk);
            }
            return Ok((String::from_utf8_lossy(&body).into_owned(), target));
        }
        Err("facebook: too many redirects".into())
    }
}

#[cfg(test)]
mod tests;
