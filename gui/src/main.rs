// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use dlcore::util::looks_like_url;
use dlcore::{Manager, NewDownload, Snapshot, Status};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

slint::include_modules!();

/// Connects a window callback to a body that gets the live window and the borrowed `App`.
macro_rules! on {
    ($ui:ident, $app:ident, $setter:ident, || $body:block) => {{
        let ui_w = $ui.as_weak();
        let app_c = $app.clone();
        $ui.$setter(move || {
            #[allow(unused_variables)]
            let $ui = ui_w.upgrade().unwrap();
            #[allow(unused_mut)]
            let mut $app = app_c.borrow_mut();
            $body
        });
    }};
    ($ui:ident, $app:ident, $setter:ident, |$($arg:ident),*| $body:block) => {{
        let ui_w = $ui.as_weak();
        let app_c = $app.clone();
        $ui.$setter(move |$($arg),*| {
            #[allow(unused_variables)]
            let $ui = ui_w.upgrade().unwrap();
            #[allow(unused_mut)]
            let mut $app = app_c.borrow_mut();
            $body
        });
    }};
}

mod actions;
mod batch;
mod browser_controller;
mod browser_setup;
mod desktop;
mod lang;
mod list_callbacks;
mod queue_file;
mod reveal;
mod rows;
mod settings_form;
mod sort;
mod startup;
mod tick;
mod tools;
mod tray;
mod view;
mod window_placement;
mod window_state;

#[cfg(test)]
use lang::apply_lang;
use lang::set_languages_model;
use view::{Models, Shown, kbs, parse_kbs, refresh_now};
use window_state::{restore_main, select_renderer};
#[cfg(test)]
use {
    view::{open_compact, refresh, sync_model},
    window_state::{
        active, minimize_to_tray, request_exit, schedule_initial_placement, show_compact,
    },
};

struct App {
    mgr: Option<Manager>,
    filter: i32,
    selected: Option<u64>,
    visible: Vec<u64>,
    /// Lowercase, trimmed list search; empty shows every download.
    search: String,
    sort: sort::Sort,
    last_clip: String,
    clipboard: Option<arboard::Clipboard>,
    models: Models,
    shown: Shown,
}

impl App {
    fn new(mgr: Manager) -> Self {
        Self {
            mgr: Some(mgr),
            filter: 0,
            selected: None,
            visible: vec![],
            search: String::new(),
            sort: Default::default(),
            last_clip: String::new(),
            clipboard: None,
            models: Models::new(),
            shown: Shown::default(),
        }
    }

    fn mgr(&self) -> &Manager {
        self.mgr.as_ref().unwrap()
    }
}

fn open_add(ui: &AppWindow, url: &str) {
    ui.set_add_url(url.into());
    ui.set_add_folder("".into());
    ui.set_add_conns(0);
    ui.set_add_checksum("".into());
    ui.set_add_start(true);
    ui.set_add_kind(0);
    ui.set_add_error("".into());
    ui.set_add_open(true);
}

fn main() -> Result<(), slint::PlatformError> {
    if let Some(code) = startup::browser_flags() {
        std::process::exit(code);
    }
    // Single instance: if the app already runs, hand our URLs to it and quit.
    let cli_urls: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| looks_like_url(a))
        .collect();
    let start_in_tray = std::env::args().any(|a| a == dlcore::autostart::TRAY_FLAG);
    if startup::hand_over(&cli_urls, start_in_tray) {
        return Ok(());
    }
    select_renderer();
    let mgr = Manager::new(&startup::state_dir());
    let settings = mgr.settings();
    if settings.launch_at_login {
        // Keep the sign-in entry pointing at this copy after an update or a move.
        if let Err(e) = startup::set_launch_at_login(true) {
            eprintln!("{e}");
        }
    }
    // URLs on the command line are queued right away (e.g. from a browser or script).
    for a in cli_urls {
        mgr.add(NewDownload {
            url: a,
            start: true,
            ..Default::default()
        });
    }
    let ipc_rx = startup::serve_ipc(&mgr);

    let ui = AppWindow::new()?;
    lang::apply_lang(&settings.language);
    set_languages_model(&ui);
    let compact = CompactWindow::new()?;
    let tray = Rc::new(tray::Tray::new().ok());
    ui.set_tray_available(tray.as_ref().as_ref().is_some_and(|t| t.available()));

    let mut clipboard = arboard::Clipboard::new().ok();
    let last_clip = clipboard
        .as_mut()
        .and_then(|c| c.get_text().ok())
        .unwrap_or_default();
    let app = Rc::new(RefCell::new(App {
        last_clip,
        clipboard,
        ..App::new(mgr)
    }));
    app.borrow().models.bind(&ui, &compact);
    browser_controller::bind(&ui, &app);
    let desktop = desktop::bind(&ui, &compact, &app)?;
    let tools = tools::bind(&ui, &app)?;
    actions::bind(&ui, &app);
    queue_file::bind(&ui, &app);

    refresh_now(&ui, &mut app.borrow_mut());

    window_state::bind(&ui, &compact, &app, &tray);
    let timer = tick::start(&ui, &compact, &app, &tray, desktop.log_window(), ipc_rx);
    list_callbacks::bind(&ui, &app);
    settings_form::bind(&ui, &app);

    // A sign-in launch stays hidden; the tick shows the window if no tray icon appears.
    if !start_in_tray {
        ui.show()?;
    }
    window_state::schedule_initial_placement(&ui);
    let result = slint::run_event_loop_until_quit();
    drop(timer);
    drop(desktop);
    drop(tools);
    let _ = std::fs::remove_file(dlcore::ipc::endpoint_path(&startup::state_dir()));
    if let Some(m) = app.borrow_mut().mgr.take() {
        m.shutdown();
    }
    result
}

#[cfg(test)]
#[path = "../../core/tests/server/mod.rs"]
#[rustfmt::skip]
mod fixture_server;

#[cfg(test)]
#[path = "tests/model_sync.rs"]
mod model_sync_tests;

#[cfg(test)]
#[path = "tests/lifecycle.rs"]
mod lifecycle_tests;

#[cfg(test)]
#[path = "tests/refresh.rs"]
mod refresh_tests;

#[cfg(test)]
#[path = "tests/list.rs"]
mod list_tests;
