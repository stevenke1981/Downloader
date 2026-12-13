//! Adding downloads: validation, duplicate detection and task construction.
use super::{Entry, Manager, NewDownload};
use crate::category::Category;
use crate::limiter::RateLimiter;
use crate::settings::Settings;
use crate::task::{DownloadKind, Status, Task};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

impl Manager {
    /// Id of a queued, running or failed download of the same URL and kind.
    pub fn find_duplicate(&self, url: &str) -> Option<u64> {
        self.duplicate_of(url, None)
    }

    pub(super) fn duplicate_of(&self, url: &str, kind: Option<DownloadKind>) -> Option<u64> {
        let url = url.trim();
        self.inner.entries.lock().unwrap().iter().find_map(|e| {
            let t = e.task.lock().unwrap();
            (t.url == url && t.status != Status::Completed && kind.is_none_or(|k| k == t.kind))
                .then_some(t.id)
        })
    }
    pub fn add(&self, d: NewDownload) -> u64 {
        self.try_add(d).unwrap_or_else(|error| {
            eprintln!("download was not added: {error}");
            0
        })
    }

    pub fn try_add(&self, d: NewDownload) -> Result<u64, String> {
        self.add_many(vec![d]).pop().expect("one result per item")
    }

    /// The checks that need nothing but the request itself.
    fn validate_new(d: &NewDownload) -> Result<(), String> {
        crate::util::validate_source(d.url.trim())?;
        if d.connections
            .is_some_and(|count| !(1..=32).contains(&count))
        {
            return Err("connections must be 1–32".into());
        }
        crate::task::validate_headers(&d.headers)?;
        if let Some(ua) = &d.user_agent
            && (ua.len() > 512 || reqwest::header::HeaderValue::from_str(ua).is_err())
        {
            return Err("invalid user agent".into());
        }
        if let Some(referer) = &d.referer
            && reqwest::header::HeaderValue::from_str(referer).is_err()
        {
            return Err("invalid referer".into());
        }
        if d.mirrors.len() > 8 {
            return Err("invalid mirrors: at most 8 are allowed".into());
        }
        for m in &d.mirrors {
            let m = m.trim();
            crate::util::validate_source(m)?;
            let lower = m.to_ascii_lowercase();
            if !(lower.starts_with("http://") || lower.starts_with("https://")) {
                return Err("invalid mirrors: only http(s) links are allowed".into());
            }
        }
        Ok(())
    }

    /// Build the task for a validated request.
    fn new_task(&self, d: NewDownload, id: u64, s: &Settings) -> Task {
        let name = d
            .file_name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| crate::util::name_from_url(&d.url));
        let cat = Category::from_name(&name);
        let limit = d.speed_limit.unwrap_or(s.per_download_limit);
        let cookie = match d.cookie.filter(|c| !c.trim().is_empty()) {
            Some(c) if usable_cookie(&c) => Some(c),
            Some(_) => {
                // Never print the value: it is a session secret.
                eprintln!(
                    "a cookie was dropped: it is not a valid HTTP header value or is longer than 8 KiB"
                );
                None
            }
            None => None,
        };
        let had_cookie = cookie.is_some();
        let origin = crate::site::url_origin(d.url.trim());
        let rule = origin
            .as_ref()
            .and_then(|origin| s.site_rules.iter().find(|r| &r.host == origin));
        let authorization = origin
            .as_ref()
            .and_then(|origin| self.inner.credentials.lock().unwrap().get(origin).cloned());
        Task {
            id,
            url: d.url.trim().to_string(),
            kind: d.kind,
            // An empty folder (`"dir": ""` from the remote API or an import) would mean the
            // working directory.
            dir: d
                .dir
                .filter(|dir| !dir.as_os_str().is_empty())
                .unwrap_or_else(|| s.folder_for_name(&name, cat)),
            connections: d
                .connections
                .unwrap_or_else(|| rule.map_or(s.max_connections, |r| r.connections))
                .clamp(1, 32),
            authorization,
            speed_limit: limit,
            checksum: d.checksum,
            priority: d.priority,
            category: cat,
            status: if d.start {
                Status::Queued
            } else {
                Status::Paused
            },
            added: chrono::Utc::now().timestamp(),
            referer: d.referer.filter(|r| r.starts_with("http")),
            suggested_name: d.file_name,
            checksum_urls: d.checksum_urls,
            cookie,
            had_cookie,
            headers: d.headers,
            user_agent: d.user_agent.filter(|u| !u.trim().is_empty()),
            mirrors: d
                .mirrors
                .into_iter()
                .map(|m| m.trim().to_string())
                .collect(),
            conflict: d.conflict.unwrap_or(s.conflict),
            ..Default::default()
        }
    }

    /// Add several downloads with one pass over the queue, one save and one dispatch. Each item is
    /// validated and checked for duplicates (`unique`) in order, so a duplicate of an earlier item of
    /// the same batch is refused like a duplicate of an existing download.
    pub(super) fn add_many(&self, items: Vec<NewDownload>) -> Vec<Result<u64, String>> {
        let checked: Vec<_> = items
            .into_iter()
            .map(|d| Self::validate_new(&d).map(|()| d))
            .collect();
        let s = self.settings();
        let mut results = Vec::with_capacity(checked.len());
        let mut entries = self.inner.entries.lock().unwrap();
        // Unfinished (url, kind) -> id of the first such download; built once, on the first `unique` item.
        let mut index: Option<HashMap<(String, DownloadKind), u64>> = None;
        let mut added = false;
        for item in checked {
            let d = match item {
                Ok(d) => d,
                Err(e) => {
                    results.push(Err(e));
                    continue;
                }
            };
            let url = d.url.trim().to_string();
            if d.unique {
                let known = index.get_or_insert_with(|| {
                    let mut known = HashMap::new();
                    for e in entries.iter() {
                        let t = e.task.lock().unwrap();
                        if t.status != Status::Completed {
                            known.entry((t.url.clone(), t.kind)).or_insert(t.id);
                        }
                    }
                    known
                });
                if let Some(other) = known.get(&(url.clone(), d.kind)) {
                    results.push(Err(format!("duplicate: already queued as #{other}")));
                    continue;
                }
            }
            let kind = d.kind;
            let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
            let limit = d.speed_limit.unwrap_or(s.per_download_limit);
            let t = self.new_task(d, id, &s);
            if let Some(known) = index.as_mut() {
                known.entry((url, kind)).or_insert(id);
            }
            entries.push(Entry {
                limiter: Arc::new(RateLimiter::new(limit)),
                last_bytes: t.downloaded(),
                task: Arc::new(Mutex::new(t)),
                cancel: None,
                handle: None,
                speed: 0.0,
            });
            added = true;
            results.push(Ok(id));
        }
        drop(entries);
        if added {
            self.save_async();
            self.inner.dispatch();
        }
        results
    }
}

/// A cookie can be sent as a header value and is within a sane size. Anything else would make every request fail to build.
pub(super) fn usable_cookie(c: &str) -> bool {
    reqwest::header::HeaderValue::from_str(c).is_ok() && c.len() <= 8192
}
