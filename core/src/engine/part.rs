//! The `.part` file: disk-space check, opening, preallocation and the Windows sparse flag.
//!
//! With several connections the file is written at several places at once. NTFS fills everything
//! between the written end of a file and a write beyond it with zeros, inside that write call, so
//! a preallocated .part would first be written once with zeros. A sparse file has no such gap to
//! fill. Other systems leave a hole on `set_len` anyway.
use super::*;
use std::path::Path;

/// Opens the .part for writing: emptied and preallocated when the task has no progress to keep.
pub(super) fn open(task: &Mutex<Task>, part: &Path, conns: u32) -> Result<File, Fail> {
    std::fs::create_dir_all(part.parent().unwrap())
        .map_err(|e| Fail::Local(format!("cannot create folder: {e}")))?;
    let (done, total) = {
        let t = task.lock().unwrap();
        (t.downloaded(), t.total)
    };
    let need = space_needed(total, done, allocated(part));
    if need > 0
        && let Some(free) = util::free_space(part.parent().unwrap())
        && need > free
    {
        return Err(Fail::Local(format!(
            "not enough disk space: need {}, {} free",
            util::human_size(need),
            util::human_size(free)
        )));
    }
    let fresh = done == 0;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(fresh)
        .open(part)
        .map_err(|e| Fail::Local(format!("cannot open {}: {e}", part.display())))?;
    if splits(conns, total) {
        // Volumes without sparse files refuse; the zero filling is then only slower.
        let _ = set_sparse(&file, true);
    }
    if let (true, Some(n)) = (fresh, total) {
        let _ = file.set_len(n);
    }
    Ok(file)
}

/// Whether more than one connection will write to a file of this size.
fn splits(conns: u32, total: Option<u64>) -> bool {
    conns > 1 && total.is_some_and(|n| n >= 2 * MIN_SPLIT)
}

/// Bytes the volume must still provide. Only what the .part really occupies (and so either keeps
/// or gives back when it is emptied) is there already; its length says nothing, because a sparse
/// file reserves no space. Downloaded bytes count even if the system has not yet placed them.
fn space_needed(total: Option<u64>, done: u64, allocated: u64) -> u64 {
    total.map_or(0, |n| n.saturating_sub(allocated.max(done)))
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

/// Sets or clears the sparse flag. Clearing needs a completely written file.
#[cfg(windows)]
fn set_sparse(file: &File, on: bool) -> std::io::Result<()> {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            device: *mut c_void,
            code: u32,
            input: *const c_void,
            input_len: u32,
            output: *mut c_void,
            output_len: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
    }
    const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
    // FILE_SET_SPARSE_BUFFER: one BOOLEAN.
    let input = u8::from(on);
    let mut returned = 0u32;
    // SAFETY: the handle is open for the call and not overlapped; the input is one readable byte
    // and `returned` is valid for writes.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            (&raw const input).cast(),
            1,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn set_sparse(_: &File, _: bool) -> std::io::Result<()> {
    Ok(())
}

/// Makes a completely written file an ordinary one again: Windows refuses to mount a sparse ISO
/// or VHD. This writes cached data to disk first, so it can block for a while.
pub(super) fn clear_sparse(file: &File) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;
        if !file
            .metadata()
            .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE != 0)
        {
            return;
        }
    }
    // The content is right either way, so a refusal is no reason to fail the download.
    let _ = set_sparse(file, false);
}

#[cfg(test)]
mod tests {
    use super::*;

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
        if set_sparse(&file, true).is_err() {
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
    fn several_connections_need_a_file_worth_splitting() {
        assert!(splits(2, Some(2 * MIN_SPLIT)));
        assert!(!splits(2, Some(2 * MIN_SPLIT - 1)));
        assert!(!splits(1, Some(1 << 30)));
        assert!(!splits(8, None));
    }
}
