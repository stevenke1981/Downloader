//! Main window, compact window and tray: which one is shown, and leaving the app.
use crate::actions::show_notice;
use crate::view::open_compact;
use crate::{App, AppWindow, CompactWindow, Tr, tray::Tray, window_placement};
use dlcore::Status;
use slint::ComponentHandle;
use slint::winit_030::WinitWindowAccessor;
use std::cell::RefCell;
use std::rc::Rc;

/// On Windows prefer the Skia renderer: the software renderer's partial presentation
/// can leave regions of the window unpainted (desktop shows through).
pub(super) fn select_renderer() {
    #[cfg(windows)]
    if std::env::var_os("SLINT_BACKEND").is_none() {
        let skia = slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name("skia".into())
            .select();
        if skia.is_err() {
            let _ = slint::BackendSelector::new()
                .backend_name("winit".into())
                .renderer_name("software".into())
                .select();
        }
    }
}

pub(super) fn schedule_initial_placement(_ui: &AppWindow) {
    #[cfg(windows)]
    {
        // Slint creates the native window after entering the event loop. Waiting
        // for that window avoids silently skipping placement before HWND exists.
        let weak = _ui.as_weak();
        if let Err(error) = slint::spawn_local(async move {
            if let Some(ui) = weak.upgrade() {
                match ui.window().winit_window().await {
                    Ok(native) => {
                        drop(native);
                        window_placement::fit_initial_window(ui.window());
                    }
                    Err(error) => eprintln!("Cannot position initial window: {error}"),
                }
            }
        }) {
            eprintln!("Cannot schedule initial window placement: {error}");
        }
    }
}

pub(super) fn restore_main(ui: &AppWindow, compact: &CompactWindow) {
    if ui.show().is_ok() {
        ui.window().set_minimized(false);
        ui.window().with_winit_window(|w| w.focus_window());
        let _ = compact.hide();
    }
}

pub(super) fn show_compact(ui: &AppWindow, compact: &CompactWindow) {
    if ui.get_exit_open() {
        restore_main(ui, compact);
        return;
    }
    if compact.show().is_ok() {
        compact.window().set_minimized(false);
        compact.window().with_winit_window(|w| w.focus_window());
        let _ = ui.hide();
    }
}

pub(super) fn active(status: Status) -> bool {
    matches!(
        status,
        Status::Queued | Status::Downloading | Status::Verifying
    )
}

pub(super) fn minimize_to_tray(ui: &AppWindow, compact: &CompactWindow, available: bool) {
    if ui.get_exit_open() {
        restore_main(ui, compact);
        return;
    }
    if available {
        let _ = compact.hide();
        let _ = ui.hide();
    } else {
        restore_main(ui, compact);
        show_notice(ui, ui.global::<Tr>().invoke_tray_unavailable(), true);
    }
}

pub(super) fn request_exit(ui: &AppWindow, compact: &CompactWindow, app: &Rc<RefCell<App>>) {
    restore_main(ui, compact);
    let busy = app
        .borrow()
        .mgr()
        .snapshots()
        .iter()
        .any(|s| active(s.status));
    if busy {
        ui.set_exit_open(true);
        return;
    }
    let _ = slint::quit_event_loop();
}

/// Wires the window switches, the tray button and both close buttons.
pub(super) fn bind(
    ui: &AppWindow,
    compact: &CompactWindow,
    app: &Rc<RefCell<App>>,
    tray: &Rc<Option<Tray>>,
) {
    ui.on_exit_confirmed(|| {
        let _ = slint::quit_event_loop();
    });
    let (uw, cw, a) = (ui.as_weak(), compact.as_weak(), app.clone());
    ui.on_compact_clicked(move || {
        if let (Some(u), Some(c)) = (uw.upgrade(), cw.upgrade()) {
            open_compact(&u, &c, &a);
        }
    });
    let (uw, cw) = (ui.as_weak(), compact.as_weak());
    compact.on_restore(move || {
        if let (Some(u), Some(c)) = (uw.upgrade(), cw.upgrade()) {
            restore_main(&u, &c);
        }
    });
    let (uw, cw) = (ui.as_weak(), compact.as_weak());
    compact.window().on_close_requested(move || {
        if let (Some(u), Some(c)) = (uw.upgrade(), cw.upgrade()) {
            restore_main(&u, &c);
        }
        slint::CloseRequestResponse::KeepWindowShown
    });
    let (uw, cw, t) = (ui.as_weak(), compact.as_weak(), tray.clone());
    ui.on_tray_clicked(move || {
        if let (Some(u), Some(c)) = (uw.upgrade(), cw.upgrade()) {
            minimize_to_tray(&u, &c, t.as_ref().as_ref().is_some_and(|t| t.available()));
        }
    });
    let (uw, cw, a) = (ui.as_weak(), compact.as_weak(), app.clone());
    ui.on_exit_clicked(move || {
        if let (Some(u), Some(c)) = (uw.upgrade(), cw.upgrade()) {
            request_exit(&u, &c, &a);
        }
    });
    let (uw, cw, a) = (ui.as_weak(), compact.as_weak(), app.clone());
    ui.window().on_close_requested(move || {
        if let (Some(u), Some(c)) = (uw.upgrade(), cw.upgrade()) {
            request_exit(&u, &c, &a);
        }
        slint::CloseRequestResponse::KeepWindowShown
    });
}
