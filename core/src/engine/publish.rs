//! After the transfer: is the file complete, and under which name is it published.
use super::*;
use std::path::Path;

/// Renames the finished .part to its final name. `last_err` is what the connections reported; it
/// only matters when bytes are missing.
pub(super) async fn publish(
    task: &Mutex<Task>,
    src: &Source,
    p: &Probe,
    part: &Path,
    wanted: &mut Option<String>,
    last_err: Option<Fail>,
) -> Result<(), Fail> {
    let (complete, total, final_path) = {
        let t = task.lock().unwrap();
        let complete = t.segments.iter().all(Seg::done);
        let total = t.total.unwrap_or_else(|| t.downloaded());
        (complete, total, t.final_path())
    };
    if !complete {
        return Err(last_err.unwrap_or_else(|| Fail::Source("download incomplete".into())));
    }
    // Every byte of [0, total) must belong to exactly one finished segment.
    check_tiling(&task.lock().unwrap().segments, total)
        .map_err(|e| Fail::Local(format!("download incomplete: {e}")))?;
    {
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(part)
            .map_err(|e| Fail::Local(e.to_string()))?;
        let len = f.metadata().map_err(|e| Fail::Local(e.to_string()))?.len();
        if len < total {
            // Something cut the file; extending it would publish zeros.
            return Err(Fail::Local(format!(
                "download incomplete: the .part file has {len} of {total} bytes"
            )));
        }
        f.set_len(total).map_err(|e| Fail::Local(e.to_string()))?;
        let _ = tokio::task::spawn_blocking(move || part::clear_sparse(&f)).await;
    }
    let final_path = if final_path.exists() {
        let mut t = task.lock().unwrap();
        match t.conflict {
            // Publish beside the old file; it is replaced after verification.
            ConflictPolicy::Overwrite => {
                *wanted = Some(t.file_name.clone());
                let n = util::unique_name(&t.dir, &t.file_name);
                t.file_name = n;
                t.final_path()
            }
            ConflictPolicy::Skip => {
                return Err(Fail::Local(format!(
                    "file exists: {}",
                    final_path.display()
                )));
            }
            ConflictPolicy::Rename => {
                let n = util::unique_name(&t.dir, &t.file_name);
                t.file_name = n;
                t.final_path()
            }
        }
    } else {
        final_path
    };
    let len = std::fs::metadata(part)
        .map_err(|e| Fail::Local(e.to_string()))?
        .len();
    if len != total || p.total.is_some_and(|n| n != total) {
        return Err(Fail::Local(format!(
            "size mismatch: file has {len} bytes, server reported {}",
            p.total.unwrap_or(total)
        )));
    }
    std::fs::rename(part, &final_path).map_err(|e| Fail::Local(format!("rename failed: {e}")))?;
    if src.mirror.is_none() {
        task.lock().unwrap().append_log("HTTP output published");
    }
    Ok(())
}
