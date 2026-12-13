//! Download queue: concurrency limit, priorities, scheduler, persistence.
mod add;
mod automation;
mod control;
mod models;
mod persistence;
mod scheduler;
mod settings_api;
mod snapshots;
mod transfer;

use crate::automation::Action;
use crate::category::Category;
use crate::checksum::Checksum;
use crate::engine::{self, Ctx, Outcome};
use crate::limiter::RateLimiter;
use crate::modules::{HookEvent, Registry};
use crate::settings::Settings;
use crate::task::{DownloadKind, Status, Task};
use persistence::{load_json, write_atomic};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

struct Entry {
    task: Arc<Mutex<Task>>,
    limiter: Arc<RateLimiter>,
    cancel: Option<CancellationToken>,
    handle: Option<JoinHandle<()>>,
    speed: f64,
    last_bytes: u64,
}

impl Entry {
    fn running(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_finished())
    }
}

struct Inner {
    entries: Mutex<Vec<Entry>>,
    settings: Mutex<Settings>,
    client: Mutex<reqwest::Client>,
    protocol_client: Mutex<reqwest::Client>,
    global: Arc<RateLimiter>,
    dir: PathBuf,
    next_id: AtomicU64,
    rt: tokio::runtime::Handle,
    /// Bytes of the last downloads.json written, so unchanged autosaves are skipped.
    last_saved: Mutex<Vec<u8>>,
    /// Set when downloads.json existed but could not be read: saves go to downloads.json.recovered so the
    /// user's list is never replaced with this session's.
    save_disabled: AtomicBool,
    credentials: Mutex<HashMap<String, String>>,
    automation_log: Mutex<Vec<String>>,
    /// External modules found in `<state dir>/modules`; rebuilt whenever settings change.
    modules: Mutex<Arc<Registry>>,
}

pub use models::{NewDownload, Snapshot};
pub use transfer::ImportReport;

struct RuntimeOwner(Option<tokio::runtime::Runtime>);

impl std::ops::Deref for RuntimeOwner {
    type Target = tokio::runtime::Runtime;
    fn deref(&self) -> &Self::Target {
        self.0.as_ref().expect("manager runtime")
    }
}

impl Drop for RuntimeOwner {
    fn drop(&mut self) {
        // A remote-control clone can be the last owner to leave an async task.
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

#[derive(Clone)]
pub struct Manager {
    inner: Arc<Inner>,
    rt: Arc<RuntimeOwner>,
}

impl Manager {
    /// `dir` holds settings.json and downloads.json.
    pub fn new(dir: &Path) -> Manager {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(4)
            .build()
            .expect("tokio runtime");
        let (settings, _) = load_json::<Settings>(&dir.join("settings.json"));
        let (mut tasks, tasks_readable) = load_json::<Vec<Task>>(&dir.join("downloads.json"));
        for t in &mut tasks {
            if matches!(t.status, Status::Downloading | Status::Verifying) {
                t.status = Status::Queued;
            }
            normalize_loaded(t, &settings);
        }
        let next = tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let client = settings
            .build_client()
            .or_else(|_| Settings::default().build_client())
            .expect("http client");
        let global = Arc::new(RateLimiter::new(settings.effective_global_limit()));
        let protocol_client = settings
            .build_protocol_client()
            .or_else(|_| Settings::default().build_protocol_client())
            .expect("native protocol client");
        let entries = tasks
            .into_iter()
            .map(|t| Entry {
                limiter: Arc::new(RateLimiter::new(t.speed_limit)),
                // Start counting from what's already on disk, or a resumed job shows a bogus speed spike.
                last_bytes: t.downloaded(),
                task: Arc::new(Mutex::new(t)),
                cancel: None,
                handle: None,
                speed: 0.0,
            })
            .collect();
        let modules = Registry::load(&settings.modules, &dir.join("modules"));
        let inner = Arc::new(Inner {
            entries: Mutex::new(entries),
            settings: Mutex::new(settings),
            client: Mutex::new(client),
            protocol_client: Mutex::new(protocol_client),
            global,
            dir: dir.to_path_buf(),
            next_id: AtomicU64::new(next),
            rt: rt.handle().clone(),
            last_saved: Mutex::new(Vec::new()),
            save_disabled: AtomicBool::new(!tasks_readable),
            credentials: Mutex::new(HashMap::new()),
            automation_log: Mutex::new(Vec::new()),
            modules: Mutex::new(modules),
        });
        let tick = inner.clone();
        rt.spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_millis(500));
            let mut last = Instant::now();
            let mut last_save = Instant::now();
            loop {
                iv.tick().await;
                let dt = last.elapsed().as_secs_f64().max(0.001);
                last = Instant::now();
                tick.tick(dt);
                if last_save.elapsed() > Duration::from_secs(3) {
                    last_save = Instant::now();
                    tick.save();
                }
            }
        });
        Manager {
            inner,
            rt: Arc::new(RuntimeOwner(Some(rt))),
        }
    }
}

/// A saved task's name and folder come from a file anyone could have edited: keep the name a
/// single path component, and give a task without a folder the configured one rather than the
/// working directory.
fn normalize_loaded(t: &mut Task, settings: &Settings) {
    t.file_name = t.safe_name();
    if t.dir.as_os_str().is_empty() {
        t.dir = settings.folder_for_name(&t.display_name(), t.category);
    }
}

#[cfg(test)]
mod tests;
