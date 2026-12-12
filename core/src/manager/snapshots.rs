//! Read-only task views for the GUI and the remote API.
use super::{Entry, Manager, Snapshot, Status, Task};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

impl Entry {
    /// What a snapshot needs from the entry itself, so the entries lock can be released before the
    /// task is read and cloned.
    fn view(&self) -> (Arc<Mutex<Task>>, f64, bool) {
        (self.task.clone(), self.speed, self.running())
    }
}

fn snapshot_of((task, speed, running): (Arc<Mutex<Task>>, f64, bool)) -> Snapshot {
    let t = task.lock().unwrap();
    let downloaded = t.downloaded();
    let running = running && t.status == Status::Downloading;
    let speed = if running { speed } else { 0.0 };
    let eta = match (t.total, speed > 1.0) {
        (Some(n), true) => Some(((n.saturating_sub(downloaded)) as f64 / speed) as u64),
        _ => None,
    };
    Snapshot {
        id: t.id,
        url: t.url.clone(),
        name: t.display_name(),
        path: if t.file_name.is_empty() || !crate::protocols::owns_output(&t) {
            t.dir.clone()
        } else {
            t.final_path()
        },
        total: t.total,
        downloaded,
        speed,
        eta,
        status: t.status,
        category: t.category,
        error: t.error.clone(),
        segments: t.segments.iter().map(|s| (s.start, s.pos, s.end)).collect(),
        connections: t.connections,
        active_connections: if running {
            t.segments.iter().filter(|s| s.busy).count() as u32
        } else {
            0
        },
        speed_limit: t.speed_limit,
        priority: t.priority,
        resumable: t.resumable,
        verification: t.verification.clone(),
        verify_progress: match t.total {
            Some(n) if n > 0 => {
                (t.verify_done.load(Ordering::Relaxed) as f64 / n as f64).min(1.0) as f32
            }
            _ => 0.0,
        },
        kind: t.kind,
        log: t.log.clone(),
    }
}

impl Manager {
    pub fn snapshots(&self) -> Vec<Snapshot> {
        let views: Vec<_> = self
            .inner
            .entries
            .lock()
            .unwrap()
            .iter()
            .map(Entry::view)
            .collect();
        views.into_iter().map(snapshot_of).collect()
    }

    /// One download's snapshot, without reading any other task.
    pub fn snapshot(&self, id: u64) -> Option<Snapshot> {
        self.with(id, |e| e.view()).map(snapshot_of)
    }

    /// Whether a download with this id is in the list.
    pub fn contains(&self, id: u64) -> bool {
        self.with(id, |_| ()).is_some()
    }

    /// Ids in list order.
    pub(super) fn ids(&self) -> Vec<u64> {
        let tasks: Vec<_> = self
            .inner
            .entries
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.task.clone())
            .collect();
        tasks.iter().map(|t| t.lock().unwrap().id).collect()
    }
}
