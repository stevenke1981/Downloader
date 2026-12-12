//! The 500 ms timer: tray and IPC commands, the view refresh and the clipboard watcher.
use crate::actions::{self, show_notice};
use crate::view::{open_compact, refresh_now, sync_compact};
use crate::window_state::{minimize_to_tray, request_exit, restore_main};
use crate::{App, AppWindow, CompactWindow, LogWindow, Tr, open_add, tray};
use dlcore::NewDownload;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// Ticks (500 ms each) the tray icon gets to register before a hidden app shows its window.
const TRAY_GRACE_TICKS: u32 = 10;

/// With every window hidden only the tray text is left to update, once per this many ticks.
const HIDDEN_REFRESH_TICKS: u32 = 4;

/// Starts the timer; it runs until the returned handle is dropped.
pub(super) fn start(
    ui: &AppWindow,
    compact: &CompactWindow,
    app: &Rc<RefCell<App>>,
    tray: &Rc<Option<tray::Tray>>,
    log: slint::Weak<LogWindow>,
    ipc_rx: Receiver<dlcore::ipc::Command>,
) -> slint::Timer {
    let timer = slint::Timer::default();
    let (ui_w, app) = (ui.as_weak(), app.clone());
    let (compact_w, tray) = (compact.as_weak(), tray.clone());
    let mut ticks = 0u32;
    let mut tray_text = String::new();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(500),
        move || {
            let Some(ui) = ui_w.upgrade() else { return };
            let Some(compact) = compact_w.upgrade() else {
                return;
            };
            let available = tray.as_ref().as_ref().is_some_and(|t| t.available());
            ui.set_tray_available(available);
            if !available
                && ticks >= TRAY_GRACE_TICKS
                && !ui.window().is_visible()
                && !compact.window().is_visible()
            {
                minimize_to_tray(&ui, &compact, false);
            }
            if let Some(t) = tray.as_ref() {
                for action in t.actions() {
                    match action {
                        tray::Action::Restore => restore_main(&ui, &compact),
                        tray::Action::Compact => open_compact(&ui, &compact, &app),
                        tray::Action::Exit => request_exit(&ui, &compact, &app),
                    }
                }
            }
            let mut a = app.borrow_mut();
            while let Ok(cmd) = ipc_rx.try_recv() {
                if let dlcore::ipc::Command::Add { downloads } = cmd {
                    for d in downloads {
                        let id = a.mgr().add(NewDownload {
                            url: d.url,
                            referer: d.referrer,
                            file_name: d.filename,
                            checksum_urls: d.checksum_urls,
                            checksum: d.checksum.as_deref().and_then(dlcore::Checksum::guess),
                            cookie: d.cookie,
                            start: true,
                            ..Default::default()
                        });
                        a.selected = Some(id);
                    }
                }
                restore_main(&ui, &compact);
            }
            // Every way back from the tray runs before this point in the same tick, so a
            // window that appears is never drawn with an old list.
            let drawn = ui.window().is_visible()
                || compact.window().is_visible()
                || log.upgrade().is_some_and(|w| w.window().is_visible());
            if drawn || ticks.is_multiple_of(HIDDEN_REFRESH_TICKS) {
                refresh_now(&ui, &mut a);
                if compact.window().is_visible() {
                    sync_compact(&ui, &compact, &mut a);
                }
                if let Some(t) = tray.as_ref() {
                    let text = format!("{} · {}", ui.get_status_line(), ui.get_total_speed());
                    if text != tray_text {
                        t.update(&text);
                        tray_text = text;
                    }
                }
            }
            ticks += 1;
            if ticks.is_multiple_of(2)
                && a.mgr().settings().watch_clipboard
                && !ui.get_add_open()
                && !ui.get_set_open()
            {
                let text = a
                    .clipboard
                    .as_mut()
                    .and_then(|c| c.get_text().ok())
                    .unwrap_or_default();
                if text != a.last_clip {
                    let snaps = a.mgr().snapshots();
                    let offer =
                        actions::clipboard_offer(&text, |link| snaps.iter().any(|s| s.url == link));
                    a.last_clip = text;
                    if let Some(links) = offer {
                        if a.mgr().settings().clipboard_auto_download {
                            // Auto mode: queue and start, no form and no window pop-up.
                            let ids = actions::clipboard_auto_add(a.mgr(), &links);
                            a.selected = ids.last().copied().or(a.selected);
                            let tr = ui.global::<Tr>();
                            show_notice(&ui, tr.invoke_links_added(ids.len() as i32), false);
                        } else {
                            // The form lives on the main window: bring it back from the
                            // tray or compact view, or the copied link is silently lost.
                            restore_main(&ui, &compact);
                            refresh_now(&ui, &mut a);
                            open_add(&ui, &links);
                        }
                    }
                }
            }
        },
    );
    timer
}
