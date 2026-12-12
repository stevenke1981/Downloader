//! Saves the unfinished downloads to a JSON file and adds the ones from such a file.
//! The dialogs and the file access run on a worker thread, so the window stays usable.
use crate::actions::show_notice;
use crate::{App, AppWindow, Tr};
use dlcore::Manager;
use dlcore::manager::ImportReport;
use slint::{ComponentHandle, SharedString};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const FILE_NAME: &str = "downloader-queue.json";

fn dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("JSON", &["json"])
}

pub(super) fn bind(ui: &AppWindow, app: &Rc<RefCell<App>>) {
    let (weak, manager) = (ui.as_weak(), app.borrow().mgr().clone());
    ui.on_export_queue(move || {
        if let Some(ui) = weak.upgrade() {
            let choose = || dialog().set_file_name(FILE_NAME).save_file();
            run(&ui, &manager, choose, export, exported);
        }
    });
    let (weak, manager) = (ui.as_weak(), app.borrow().mgr().clone());
    ui.on_import_queue(move || {
        if let Some(ui) = weak.upgrade() {
            run(&ui, &manager, || dialog().pick_file(), import, imported);
        }
    });
}

/// Asks for a file and works on it off the UI thread; `done` then reports the result in the
/// window. Nothing happens when the user cancels, or while an earlier one is still running.
fn run<T: Send + 'static>(
    ui: &AppWindow,
    manager: &Manager,
    choose: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    work: fn(&Manager, &Path) -> Result<T, String>,
    done: fn(&AppWindow, &Path, Result<T, String>),
) {
    if ui.get_queue_busy() {
        return;
    }
    ui.set_queue_busy(true);
    let (weak, manager) = (ui.as_weak(), manager.clone());
    std::thread::spawn(move || {
        let finished = choose().map(|path| {
            let result = work(&manager, &path);
            (path, result)
        });
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_queue_busy(false);
            if let Some((path, result)) = finished {
                done(&ui, &path, result);
            }
        });
    });
}

fn export(manager: &Manager, path: &Path) -> Result<(), String> {
    std::fs::write(path, manager.export_queue()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every entry is added paused, so that importing never starts a transfer by itself.
fn import(manager: &Manager, path: &Path) -> Result<ImportReport, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // Editors on Windows may save a byte order mark, which is not JSON.
    manager.import_queue(text.trim_start_matches('\u{feff}'), false)
}

fn exported(ui: &AppWindow, path: &Path, result: Result<(), String>) {
    let tr = ui.global::<Tr>();
    match result {
        Ok(()) => show_notice(
            ui,
            tr.invoke_queue_exported(path.display().to_string().into()),
            false,
        ),
        Err(error) => show_failure(ui, tr.invoke_queue_export_failed(), &error),
    }
}

fn imported(ui: &AppWindow, _: &Path, result: Result<ImportReport, String>) {
    let tr = ui.global::<Tr>();
    let report = match result {
        Ok(report) => report,
        Err(error) => return show_failure(ui, tr.invoke_queue_import_failed(), &error),
    };
    if let Some(id) = report.added.last() {
        ui.invoke_download_added(*id as i32);
    }
    let counts = tr.invoke_queue_imported(report.added.len() as i32, report.skipped.len() as i32);
    let text = match report.skipped.first() {
        Some((url, reason)) => {
            let first = tr.invoke_queue_first_skipped(format!("{url} ({reason})").into());
            format!("{counts} {first}").into()
        }
        None => counts,
    };
    show_notice(ui, text, false);
}

fn show_failure(ui: &AppWindow, prefix: SharedString, error: &str) {
    show_notice(ui, format!("{prefix} {error}"), true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::apply_lang;
    use dlcore::{NewDownload, Status};

    fn manager() -> (tempfile::TempDir, Manager) {
        let state = tempfile::tempdir().unwrap();
        let manager = Manager::new(state.path());
        (state, manager)
    }

    #[test]
    fn exported_file_imports_paused_once_and_reports_duplicates() {
        i_slint_backend_testing::init_no_event_loop();
        let (folder, source) = manager();
        for name in ["a.bin", "b.bin"] {
            source.add(NewDownload {
                url: format!("https://example.invalid/{name}"),
                start: false,
                ..Default::default()
            });
        }
        let file = folder.path().join("queue with spaces 佇列.json");
        export(&source, &file).unwrap();

        let (_state, target) = manager();
        let report = import(&target, &file).unwrap();
        assert_eq!((report.added.len(), report.skipped.len()), (2, 0));
        assert!(
            target
                .snapshots()
                .iter()
                .all(|s| s.status == Status::Paused),
            "an import must not start downloads"
        );

        // A byte order mark from an editor does not matter, and nothing is added twice.
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, format!("\u{feff}{text}")).unwrap();
        let again = import(&target, &file).unwrap();
        assert_eq!((again.added.len(), again.skipped.len()), (0, 2));
        assert_eq!(target.snapshots().len(), 2);

        let ui = AppWindow::new().unwrap();
        apply_lang("en");
        imported(&ui, &file, Ok(report));
        assert_eq!(
            ui.get_notice(),
            "Downloads imported: 2 added (paused), 0 skipped."
        );
        imported(&ui, &file, Ok(again));
        let notice = ui.get_notice();
        assert!(
            notice.starts_with("Downloads imported: 0 added (paused), 2 skipped."),
            "{notice}"
        );
        assert!(
            notice.contains("https://example.invalid/a.bin (duplicate: "),
            "{notice}"
        );
        assert!(!ui.get_notice_is_error());
        source.shutdown();
        target.shutdown();
    }

    #[test]
    fn file_errors_are_shown_and_leave_the_queue_alone() {
        i_slint_backend_testing::init_no_event_loop();
        let (folder, manager) = manager();
        let ui = AppWindow::new().unwrap();
        apply_lang("en");
        let missing = folder.path().join("missing.json");
        imported(&ui, &missing, import(&manager, &missing));
        assert!(ui.get_notice_is_error());
        let notice = ui.get_notice();
        assert!(
            notice.starts_with("Could not import the download list:")
                && notice.contains("missing.json"),
            "{notice}"
        );

        let broken = folder.path().join("broken.json");
        std::fs::write(&broken, "not json").unwrap();
        imported(&ui, &broken, import(&manager, &broken));
        assert!(ui.get_notice_is_error());
        assert!(ui.get_notice().contains("invalid queue file"));

        // A folder cannot be written as a file.
        exported(&ui, folder.path(), export(&manager, folder.path()));
        assert!(ui.get_notice_is_error());
        assert!(
            ui.get_notice()
                .starts_with("Could not export the download list:")
        );
        assert!(manager.snapshots().is_empty());
        manager.shutdown();
    }
}
