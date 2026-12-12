//! Disk space of the transfers of this process.
//!
//! A .part with holes reserves nothing, so the free space of a volume does not show what running
//! transfers have still to write there. They are listed here for as long as they run, and the
//! check of a new one counts them.
use super::*;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::sync::atomic::{AtomicU64, Ordering};

/// A running transfer that writes to `part`.
struct Transfer {
    id: u64,
    volume: String,
    part: PathBuf,
    task: Arc<Mutex<Task>>,
}

static RUNNING: Mutex<Vec<Transfer>> = Mutex::new(Vec::new());

fn running() -> MutexGuard<'static, Vec<Transfer>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keeps a transfer listed; dropping it, on whatever way out, gives the space back.
pub(super) struct Reservation(Option<u64>);

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(id) = self.0 {
            running().retain(|t| t.id != id);
        }
    }
}

/// Runs `open` if the volume of `part` has room for the rest of `task` beside the transfers that
/// are already running. No other transfer is checked before `open` has returned, so of two that
/// start together the second one sees the first.
pub(super) fn reserve<T>(
    task: &Arc<Mutex<Task>>,
    part: &Path,
    open: impl FnOnce() -> Result<T, Fail>,
) -> Result<(T, Reservation), Fail> {
    let dir = part.parent().unwrap();
    let volume = volume(dir);
    let mut running = running();
    let need = still_needed(task, part);
    // Asked before the free space: bytes written in between are then counted twice, not missed.
    let others = volume
        .as_deref()
        .map_or(0, |v| outstanding(&running, v, part));
    if need > 0
        && let Some(free) = util::free_space(dir)
        && need > free.saturating_sub(others)
    {
        let mut message = format!(
            "not enough disk space: need {}, {} free",
            util::human_size(need),
            util::human_size(free)
        );
        if others > 0 {
            message += &format!(
                ", {} of it needed by running downloads",
                util::human_size(others.min(free))
            );
        }
        return Err(Fail::Local(message));
    }
    let opened = open()?;
    let id = volume.map(|volume| {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        running.push(Transfer {
            id,
            volume,
            part: part.into(),
            task: task.clone(),
        });
        id
    });
    Ok((opened, Reservation(id)))
}

/// What the running transfers on `volume` have still to write, without one that writes `part`.
fn outstanding(running: &[Transfer], volume: &str, part: &Path) -> u64 {
    running
        .iter()
        .filter(|t| t.volume == volume && t.part != part)
        .map(|t| still_needed(&t.task, &t.part))
        .fold(0, u64::saturating_add)
}

fn still_needed(task: &Mutex<Task>, part: &Path) -> u64 {
    let (total, done) = {
        let t = task.lock().unwrap_or_else(|e| e.into_inner());
        (t.total, t.downloaded())
    };
    space_needed(total, done, allocated(part))
}

/// Bytes the volume must still provide. Only what the .part really occupies (and so either keeps
/// or gives back when it is emptied) is there already; its length says nothing, because a sparse
/// file reserves no space. Downloaded bytes count even if the system has not yet placed them: the
/// free space no longer includes them either.
fn space_needed(total: Option<u64>, done: u64, allocated: u64) -> u64 {
    total.map_or(0, |n| n.saturating_sub(allocated.max(done)))
}

/// Identifies the volume of an existing folder. `None` when the system does not say (a network
/// share, for example): such transfers are checked on their own.
#[cfg(unix)]
fn volume(dir: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    Some(std::fs::metadata(dir).ok()?.dev().to_string())
}

/// The drive letter would not do: folders can be mount points, junctions or `subst` drives.
#[cfg(windows)]
fn volume(dir: &Path) -> Option<String> {
    use std::ffi::c_void;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFinalPathNameByHandleW(
            file: *mut c_void,
            path: *mut u16,
            len: u32,
            flags: u32,
        ) -> u32;
    }
    // Needed to open a folder; no access rights are.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const VOLUME_NAME_GUID: u32 = 1;
    let folder = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)
        .ok()?;
    let mut path = vec![0u16; 1024];
    loop {
        // SAFETY: the handle is open for the call and `path` is writable for the given length.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                folder.as_raw_handle(),
                path.as_mut_ptr(),
                path.len() as u32,
                VOLUME_NAME_GUID,
            )
        } as usize;
        if n == 0 {
            return None;
        }
        if n < path.len() {
            // \\?\Volume{GUID}\folder
            let path = String::from_utf16_lossy(&path[..n]);
            return path.find('}').map(|i| path[..=i].to_string());
        }
        path.resize(n + 1, 0);
    }
}

#[cfg(not(any(windows, unix)))]
fn volume(_: &Path) -> Option<String> {
    None
}

/// Bytes of disk space `path` occupies; 0 when it does not exist or cannot be asked.
#[cfg(unix)]
fn allocated(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).map_or(0, |m| m.blocks() * 512)
}

#[cfg(windows)]
fn allocated(path: &Path) -> u64 {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    /// FILE_STANDARD_INFO
    #[repr(C)]
    #[derive(Default)]
    struct StandardInfo {
        allocation_size: i64,
        end_of_file: i64,
        number_of_links: u32,
        delete_pending: u8,
        directory: u8,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            file: *mut c_void,
            class: i32,
            info: *mut c_void,
            len: u32,
        ) -> i32;
    }
    const FILE_STANDARD_INFO: i32 = 1;
    let Ok(file) = File::open(path) else {
        return 0;
    };
    let mut info = StandardInfo::default();
    // SAFETY: the handle is open for the call, and `info` has the layout and size of the class.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FILE_STANDARD_INFO,
            (&raw mut info).cast(),
            size_of::<StandardInfo>() as u32,
        )
    };
    if ok == 0 {
        return 0;
    }
    u64::try_from(info.allocation_size).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(total: u64, done: u64) -> Arc<Mutex<Task>> {
        Arc::new(Mutex::new(Task {
            total: Some(total),
            segments: vec![Seg {
                start: 0,
                pos: done,
                end: total,
                busy: false,
            }],
            ..Default::default()
        }))
    }

    #[test]
    fn only_occupied_space_is_not_needed_again() {
        assert_eq!(space_needed(None, 10, 10), 0);
        assert_eq!(space_needed(Some(100), 0, 0), 100);
        assert_eq!(space_needed(Some(100), 30, 40), 60);
        assert_eq!(space_needed(Some(100), 30, 0), 70);
        // A .part that really is allocated to its full length (or rounded up to clusters).
        assert_eq!(space_needed(Some(100), 30, 4096), 0);
    }

    #[test]
    fn allocated_is_not_the_length() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.part");
        assert_eq!(allocated(&path), 0);
        let file = File::create(&path).unwrap();
        if part::set_sparse(&file, true).is_err() {
            return; // no sparse files here
        }
        file.set_len(64 << 20).unwrap();
        assert!(allocated(&path) < 1 << 20, "{}", allocated(&path));
        use std::io::Write;
        (&file).write_all(&vec![1; 2 << 20]).unwrap();
        file.sync_all().unwrap();
        let n = allocated(&path);
        assert!((2 << 20..8 << 20).contains(&n), "{n}");
    }

    #[test]
    fn only_other_transfers_on_the_same_volume_count() {
        let t = |id, volume: &str, part: &str, total, done| Transfer {
            id,
            volume: volume.into(),
            part: part.into(),
            task: task(total, done),
        };
        let running = [
            t(1, "C", "no-such-dir/a.part", 100, 30),
            t(2, "C", "no-such-dir/b.part", 50, 0),
            t(3, "D", "no-such-dir/c.part", 1000, 0),
        ];
        let new = Path::new("no-such-dir/new.part");
        assert_eq!(outstanding(&running, "C", new), 120);
        assert_eq!(outstanding(&running, "D", new), 1000);
        assert_eq!(outstanding(&running, "E", new), 0);
        // A transfer that is started again does not count itself.
        let own = Path::new("no-such-dir/a.part");
        assert_eq!(outstanding(&running, "C", own), 50);
    }

    #[test]
    fn a_volume_is_the_same_for_all_its_folders() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let v = volume(dir.path()).expect("the volume of a local folder");
        assert_eq!(volume(&sub), Some(v));
        assert_eq!(volume(&dir.path().join("missing")), None);
    }

    #[test]
    fn a_reservation_ends_on_every_way_out() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("a.part");
        let listed = || running().iter().filter(|t| t.part == part).count();
        let (_, held) = reserve(&task(10, 0), &part, || Ok(())).unwrap();
        assert_eq!(listed(), 1);
        drop(held);
        assert_eq!(listed(), 0);
        // The file could not be opened.
        let r = reserve(&task(10, 0), &part, || {
            Err::<(), _>(Fail::Local("cannot open".into()))
        });
        assert!(r.is_err());
        assert_eq!(listed(), 0);
        // A panic during the transfer, and one while the list is locked.
        let r = std::panic::catch_unwind(|| {
            let _held = reserve(&task(10, 0), &part, || Ok(())).unwrap();
            panic!("expected by the test");
        });
        assert!(r.is_err());
        assert_eq!(listed(), 0);
        let r = std::panic::catch_unwind(|| {
            let _ = reserve(&task(10, 0), &part, || -> Result<(), Fail> {
                panic!("expected by the test")
            });
        });
        assert!(r.is_err());
        assert_eq!(listed(), 0);
        assert!(reserve(&task(10, 0), &part, || Ok(())).is_ok());
    }
}
