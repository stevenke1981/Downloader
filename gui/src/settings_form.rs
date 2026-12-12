//! Settings dialog: fills the form, validates it and saves; plus the folder picker.
use crate::lang::{LANGS, apply_lang, set_languages_model};
use crate::startup::set_launch_at_login;
use crate::{App, AppWindow, Tr, kbs, parse_kbs, refresh_now};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

pub(super) fn bind(ui: &AppWindow, app: &Rc<RefCell<App>>) {
    on!(ui, app, on_browse, |which| {
        let current = if which == 0 {
            ui.get_add_folder()
        } else {
            ui.get_s_folder()
        };
        let start = if current.is_empty() {
            app.mgr().settings().download_dir
        } else {
            PathBuf::from(current.as_str())
        };
        match rfd::FileDialog::new().set_directory(&start).pick_folder() {
            Some(p) => p.display().to_string().into(),
            None => current,
        }
    });
    on!(ui, app, on_settings_clicked, || {
        let s = app.mgr().settings();
        ui.set_s_language(
            LANGS
                .iter()
                .position(|l| l.0 == s.language)
                .map(|i| i as i32 + 1)
                .unwrap_or(0),
        );
        ui.set_s_folder(s.download_dir.display().to_string().into());
        ui.set_s_catfolders(s.category_folders);
        ui.set_s_concurrent(s.max_concurrent as i32);
        ui.set_s_conns(s.max_connections as i32);
        ui.set_s_global(kbs(s.global_limit).into());
        ui.set_s_perdl(kbs(s.per_download_limit).into());
        ui.set_s_retries(s.retries as i32);
        ui.set_s_proxy(s.proxy.clone().into());
        ui.set_s_sched(s.schedule.enabled);
        ui.set_s_start(s.schedule.start.clone().into());
        ui.set_s_stop(s.schedule.stop.clone().into());
        ui.set_s_clip(s.watch_clipboard);
        ui.set_s_clip_auto(s.clipboard_auto_download);
        ui.set_s_login(s.launch_at_login);
        ui.set_s_verify(s.auto_verify);
        ui.set_s_error("".into());
        ui.set_set_open(true);
        ui.invoke_browser_refresh();
    });
    on!(ui, app, on_settings_ok, || {
        let mut s = app.mgr().settings();
        let li = ui.get_s_language();
        s.language = if li <= 0 {
            String::new()
        } else {
            LANGS[(li - 1) as usize].0.to_string()
        };
        s.category_folders = ui.get_s_catfolders();
        s.max_concurrent = ui.get_s_concurrent().clamp(1, 20) as u32;
        s.max_connections = ui.get_s_conns().clamp(1, 32) as u32;
        s.retries = ui.get_s_retries().clamp(0, 50) as u32;
        s.proxy = ui.get_s_proxy().trim().to_string();
        s.schedule.enabled = ui.get_s_sched();
        s.schedule.start = ui.get_s_start().trim().to_string();
        s.schedule.stop = ui.get_s_stop().trim().to_string();
        s.watch_clipboard = ui.get_s_clip();
        s.clipboard_auto_download = ui.get_s_clip_auto();
        s.auto_verify = ui.get_s_verify();
        let folder = ui.get_s_folder().trim().to_string();
        let (g, p) = (parse_kbs(&ui.get_s_global()), parse_kbs(&ui.get_s_perdl()));
        let tr = ui.global::<Tr>();
        if folder.is_empty() {
            ui.set_s_error(tr.invoke_invalid_folder());
            return;
        }
        s.download_dir = PathBuf::from(folder);
        let (Some(g), Some(p)) = (g, p) else {
            ui.set_s_error(tr.invoke_invalid_number());
            return;
        };
        if !s.schedule.valid() {
            ui.set_s_error(tr.invoke_invalid_number());
            return;
        }
        s.global_limit = g;
        s.per_download_limit = p;
        let login = ui.get_s_login();
        if login != s.launch_at_login {
            if let Err(e) = set_launch_at_login(login) {
                ui.set_s_error(e.into());
                return;
            }
            s.launch_at_login = login;
        }
        let lang = s.language.clone();
        if let Err(e) = app.mgr().set_settings(s) {
            ui.set_s_error(e.into());
            return;
        }
        apply_lang(&lang);
        set_languages_model(&ui);
        app.shown.language_changed();
        ui.set_set_open(false);
        refresh_now(&ui, &mut app);
    });
}
