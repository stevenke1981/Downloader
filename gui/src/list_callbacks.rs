//! Toolbar, list and details actions that act on the selected download.
use crate::actions::{reveal_download, show_notice};
use crate::{App, AppWindow, Tr, parse_kbs, refresh_now};
use dlcore::Status;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) fn bind(ui: &AppWindow, app: &Rc<RefCell<App>>) {
    on!(ui, app, on_start_clicked, || {
        if let Some(id) = app.selected {
            app.mgr().start(id);
        }
        refresh_now(&ui, &mut app);
    });
    on!(ui, app, on_pause_clicked, || {
        if let Some(id) = app.selected {
            app.mgr().pause(id);
        }
        refresh_now(&ui, &mut app);
    });
    on!(ui, app, on_start_all, || {
        app.mgr().start_all();
        refresh_now(&ui, &mut app);
    });
    on!(ui, app, on_pause_all, || {
        app.mgr().pause_all();
        refresh_now(&ui, &mut app);
    });
    on!(ui, app, on_delete_confirmed, || {
        if let Some(id) = app.selected.take() {
            app.mgr().remove(id, ui.get_del_file());
        }
        refresh_now(&ui, &mut app);
    });
    on!(ui, app, on_filter_clicked, |f| {
        app.filter = f;
        ui.set_filter(f);
        refresh_now(&ui, &mut app);
    });
    on!(ui, app, on_sort_clicked, |column| {
        app.sort = app.sort.clicked(column);
        refresh_now(&ui, &mut app);
    });
    on!(ui, app, on_row_clicked, |i| {
        app.selected = app.visible.get(i as usize).copied();
        refresh_now(&ui, &mut app);
    });
    on!(ui, app, on_row_double_clicked, |i| {
        let Some(id) = app.visible.get(i as usize).copied() else {
            return;
        };
        app.selected = Some(id);
        refresh_now(&ui, &mut app);
        if app
            .mgr()
            .snapshots()
            .iter()
            .any(|s| s.id == id && s.status == Status::Completed)
        {
            reveal_download(&ui, &app, id);
        }
    });
    on!(ui, app, on_open_folder, || {
        if let Some(id) = app.selected {
            reveal_download(&ui, &app, id);
        }
    });
    on!(ui, app, on_detail_apply, || {
        if let Some(id) = app.selected {
            let Some(v) = parse_kbs(&ui.get_d_limit()) else {
                show_notice(&ui, ui.global::<Tr>().invoke_invalid_number(), true);
                return;
            };
            app.mgr().set_speed_limit(id, v);
            app.mgr().set_priority(id, ui.get_d_priority() - 1);
            app.mgr().save();
        }
    });
}
