//! Before the transfer: the file name, and whether saved progress can be continued.
use super::*;
use std::path::PathBuf;

/// Brings the task in line with what the probe found: file name, segments and validators.
/// Returns the .part path and how many connections to open.
pub(super) fn prepare(
    task: &Mutex<Task>,
    src: &Source,
    p: &Probe,
    wanted: &mut Option<String>,
) -> Result<(PathBuf, u32), Fail> {
    let mut t = task.lock().unwrap();
    if let Some(k) = src.mirror {
        let partial = resumable(&t) && t.downloaded() > 0 && !t.file_name.is_empty();
        if !mirrors::accepts(t.total, partial, p) {
            t.append_log(format!(
                "HTTP mirror {k} skipped: size differs or no range support"
            ));
            return Err(Fail::Source(format!("mirror {k} skipped")));
        }
        if !partial {
            // R3: start again from byte 0 with a fresh segment plan.
            t.segments.clear();
        }
    }
    if t.file_name.is_empty() {
        choose_name(&mut t, src, p, wanted)?;
    }
    // A mirror has its own validators; R1/R2 above replace this check for it.
    let changed = src.mirror.is_none()
        && ((t.etag.is_some() && p.etag.is_some() && t.etag != p.etag)
            || (t.last_modified.is_some()
                && p.last_modified.is_some()
                && t.last_modified != p.last_modified)
            || t.total != p.total
            || !p.range
            || !resumable(&t));
    // Even without progress: a plan made for another size or for ranges must not be used.
    if changed {
        t.segments.clear();
    }
    if t.segments.is_empty() {
        t.total = p.total;
        t.segments = match (p.range, p.total) {
            (true, Some(n)) => plan_segments(n, t.connections),
            (_, Some(n)) => vec![Seg::new(0, n)],
            _ => vec![Seg::new(0, u64::MAX)],
        };
    }
    for s in &mut t.segments {
        s.busy = false;
    }
    // The primary's validators stay, so a later run can resume against the primary.
    if src.mirror.is_none() {
        t.etag = p.etag.clone();
        t.last_modified = p.last_modified.clone();
    }
    t.final_url = Some(p.url.clone());
    // A mirror's (usually empty) list never hides a digest the primary advertised.
    if src.mirror.is_none() || t.header_checksums.is_empty() {
        t.header_checksums = p.checksums.clone();
    }
    t.resumable = p.range;
    t.error = None;
    let conns = if p.range { t.connections.max(1) } else { 1 };
    if src.mirror.is_none() {
        t.append_log(format!(
            "HTTP transfer started ({conns} connection(s), ranges: {})",
            p.range
        ));
    }
    Ok((t.part_path(), conns))
}

/// Whether the saved segments can be continued: they cover the file exactly once, and the .part is
/// long enough to hold the bytes they claim. A download of unknown size never is, since it only
/// comes from a server without ranges.
fn resumable(t: &Task) -> bool {
    let Some(total) = t.total else {
        return false;
    };
    let written = t
        .segments
        .iter()
        .filter(|s| s.pos > s.start)
        .map(|s| s.pos)
        .max()
        .unwrap_or(0);
    check_tiling(&t.segments, total).is_ok()
        && std::fs::metadata(t.part_path()).is_ok_and(|m| m.is_file() && m.len() >= written)
}

/// Picks the file name and applies the conflict policy to it. Nothing is created yet.
fn choose_name(
    t: &mut Task,
    src: &Source,
    p: &Probe,
    wanted: &mut Option<String>,
) -> Result<(), Fail> {
    let suggested = t
        .suggested_name
        .as_deref()
        .map(util::sanitize)
        .filter(|n| !n.is_empty())
        .filter(|n| {
            !p.drive_download
                || !matches!(
                    n.to_ascii_lowercase().as_str(),
                    "identifier" | "uc" | "download" | "view" | "open"
                )
        });
    // A mirror names the file after the URL the user asked for, if that URL has a name.
    let server = match src.mirror {
        Some(_) => {
            let effective = t.resolved_url.as_deref().unwrap_or(&t.url);
            Some(util::name_from_url(effective))
                .filter(|n| n != "download")
                .or_else(|| p.name.clone())
        }
        None => p.name.clone(),
    };
    let name = suggested
        .or(server)
        .map(|n| util::sanitize(&n))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "download".into());
    // A leftover .part (possibly another task's) is never reused, whatever the policy.
    let policy = if t.dir.join(format!("{name}.part")).exists() {
        ConflictPolicy::Rename
    } else {
        t.conflict
    };
    t.file_name = if policy == ConflictPolicy::Overwrite && t.dir.join(&name).exists() {
        // Keep the old file until the new one is verified.
        *wanted = Some(name.clone());
        util::unique_name(&t.dir, &name)
    } else {
        util::resolve_conflict(&t.dir, &name, policy).map_err(Fail::Local)?
    };
    t.category = Category::from_name(&t.file_name);
    Ok(())
}
