//! The `.part` file: opening, preallocation and the Windows sparse flag.
//!
//! With several connections the file is written at several places at once. NTFS fills everything
//! between the written end of a file and a write beyond it with zeros, inside that write call, so
//! a preallocated .part would first be written once with zeros. A sparse file has no such gap to
//! fill. Other systems leave a hole on `set_len` anyway.
use super::space::{self, Reservation};
use super::*;
use std::path::Path;

/// Opens the .part for writing if the disk has room for the rest of the file. Keep the
/// reservation until the transfer is over.
pub(super) fn open(
    task: &Arc<Mutex<Task>>,
    part: &Path,
    conns: u32,
) -> Result<(File, Reservation), Fail> {
    std::fs::create_dir_all(part.parent().unwrap())
        .map_err(|e| Fail::Local(format!("cannot create folder: {e}")))?;
    space::reserve(task, part, || open_file(task, part, conns))
}

/// Emptied and preallocated when the task has no progress to keep.
fn open_file(task: &Mutex<Task>, part: &Path, conns: u32) -> Result<File, Fail> {
    let (done, total) = {
        let t = task.lock().unwrap();
        (t.downloaded(), t.total)
    };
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

/// Sets or clears the sparse flag. Clearing needs a completely written file.
#[cfg(windows)]
pub(super) fn set_sparse(file: &File, on: bool) -> std::io::Result<()> {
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
pub(super) fn set_sparse(_: &File, _: bool) -> std::io::Result<()> {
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
    fn several_connections_need_a_file_worth_splitting() {
        assert!(splits(2, Some(2 * MIN_SPLIT)));
        assert!(!splits(2, Some(2 * MIN_SPLIT - 1)));
        assert!(!splits(1, Some(1 << 30)));
        assert!(!splits(8, None));
    }
}
