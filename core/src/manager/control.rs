//! Start, pause, remove, per-task limits, persistence triggers and shutdown.
use super::{Entry, Manager, Status};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

impl Manager {
    /// Persist on the runtime, not the caller's thread: saving fsyncs, which can stall the GUI on a slow disk.
    /// `save_with` holds its lock across snapshot and write, so the last queued save always writes the newest state.
    pub(super) fn save_async(&self) {
        let me = self.inner.clone();
        self.rt.spawn_blocking(move || me.save());
    }

    pub(super) fn with<R>(&self, id: u64, f: impl FnOnce(&mut Entry) -> R) -> Option<R> {
        let mut es = self.inner.entries.lock().unwrap();
        es.iter_mut()
            .find(|e| e.task.lock().unwrap().id == id)
            .map(f)
    }

    /// Queue a paused/failed download (it starts when a slot is free).
    pub fn start(&self, id: u64) {
        self.with(id, |e| {
            let mut t = e.task.lock().unwrap();
            if matches!(t.status, Status::Paused | Status::Error) {
                t.status = Status::Queued;
                t.error = None;
                t.verify_retried = false;
                t.append_log("Queued by user");
            }
        });
        self.inner.dispatch();
    }

    pub fn pause(&self, id: u64) {
        self.with(id, |e| {
            let mut t = e.task.lock().unwrap();
            if matches!(t.status, Status::Queued | Status::Downloading) {
                t.status = Status::Paused;
                t.append_log("Paused by user");
                if let Some(c) = &e.cancel {
                    c.cancel();
                }
            }
        });
        self.save_async();
    }

    pub fn start_all(&self) {
        let ids = self.ids();
        ids.into_iter().for_each(|i| self.start(i));
    }
    pub fn pause_all(&self) {
        let ids = self.ids();
        ids.into_iter().for_each(|i| self.pause(i));
    }

    /// Remove from the list; optionally delete the downloaded / partial file.
    pub fn remove(&self, id: u64, delete_file: bool) {
        let entry = {
            let mut es = self.inner.entries.lock().unwrap();
            let Some(i) = es.iter().position(|e| e.task.lock().unwrap().id == id) else {
                return;
            };
            es.remove(i)
        };
        if let Some(c) = &entry.cancel {
            c.cancel();
        }
        let task = entry.task;
        let handle = entry.handle;
        self.rt.spawn(async move {
            if let Some(h) = handle {
                let _ = h.await;
            }
            // Publication can finish while cancellation is being handled; inspect the
            // final task path only once the worker (and its child process) has exited.
            let t = task.lock().unwrap().clone();
            let Ok(root) = std::fs::canonicalize(&t.dir) else {
                return;
            };
            let owned_path = |path: PathBuf| {
                std::fs::canonicalize(path)
                    .ok()
                    .filter(|path| path != &root && path.starts_with(&root))
            };
            let external = crate::protocols::handles(&t.url, t.kind);
            if !t.file_name.is_empty() && crate::protocols::owns_output(&t) {
                // Publishing renames the .part, so while there is one, a file with the final name
                // is somebody else's.
                let part = owned_path(t.part_path());
                let published = t.status == Status::Completed || part.is_none();
                if let Some(path) = part {
                    let _ = std::fs::remove_file(path);
                }
                if delete_file
                    && published
                    && let Some(path) = owned_path(t.final_path())
                {
                    if external && path.is_dir() {
                        let _ = std::fs::remove_dir_all(path);
                    } else {
                        let _ = std::fs::remove_file(path);
                    }
                }
            }
            if delete_file
                && external
                && let Some(path) = owned_path(crate::protocols::staging_path(&t))
            {
                if path.is_dir() {
                    let _ = std::fs::remove_dir_all(path);
                } else {
                    let _ = std::fs::remove_file(path);
                }
            }
        });
        self.save_async();
    }

    pub fn set_priority(&self, id: u64, p: i32) {
        self.with(id, |e| e.task.lock().unwrap().priority = p);
    }
    pub fn set_speed_limit(&self, id: u64, bps: u64) {
        self.with(id, |e| {
            e.task.lock().unwrap().speed_limit = bps;
            e.limiter.set_rate(bps);
        });
    }
    pub fn set_connections(&self, id: u64, n: u32) {
        self.with(id, |e| e.task.lock().unwrap().connections = n.clamp(1, 32));
    }

    pub fn save(&self) {
        self.save_async();
    }

    /// Handle of the manager's tokio runtime (for the IPC server).
    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.rt.handle().clone()
    }

    /// Cancel everything and persist (call before exit).
    pub fn shutdown(self) {
        {
            let es = self.inner.entries.lock().unwrap();
            for e in es.iter() {
                if let Some(c) = &e.cancel {
                    c.cancel();
                }
            }
        }
        let handles: Vec<_> = self
            .inner
            .entries
            .lock()
            .unwrap()
            .iter_mut()
            .filter_map(|e| e.handle.take())
            .collect();
        self.rt.block_on(async {
            for h in handles {
                let _ = tokio::time::timeout(Duration::from_secs(3), h).await;
            }
        });
        // Tasks that were cancelled by shutdown should resume next launch.
        self.inner.save_with(|t| {
            if t.status == Status::Downloading {
                t.status = Status::Queued
            }
        });
        if let Ok(mut owner) = Arc::try_unwrap(self.rt)
            && let Some(runtime) = owner.0.take()
        {
            runtime.shutdown_timeout(Duration::from_secs(1));
        }
    }
}
