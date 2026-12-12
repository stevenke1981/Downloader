//! Sorting, selection and scrolling of the download list, driven through the real window.
use super::refresh_tests::synthetic;
use super::*;
use crate::actions::select_relative;
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::{Key, PointerEventButton::Left, WindowEvent};
use std::time::Duration;

struct Fixture {
    ui: AppWindow,
    app: Rc<RefCell<App>>,
    snaps: Vec<Snapshot>,
    _state: tempfile::TempDir,
}

/// A shown main window with `n` synthetic downloads (the first three are running). The
/// window's own callbacks are not bound to the app: they would replace the synthetic list.
fn fixture(n: u64) -> Fixture {
    i_slint_backend_testing::init_no_event_loop();
    let state = tempfile::tempdir().unwrap();
    let mgr = Manager::new(state.path());
    let snaps = synthetic(&mgr, n);
    let app = Rc::new(RefCell::new(App::new(mgr)));
    let ui = AppWindow::new().unwrap();
    apply_lang("en");
    app.borrow()
        .models
        .bind(&ui, &CompactWindow::new().unwrap());
    let sorted = app.clone();
    ui.on_sort_clicked(move |column| {
        let mut app = sorted.borrow_mut();
        app.sort = app.sort.clicked(column);
    });
    ui.show().unwrap();
    ui.window().set_size(slint::LogicalSize::new(960.0, 640.0));
    let fixture = Fixture {
        ui,
        app,
        snaps,
        _state: state,
    };
    fixture.refresh();
    fixture
}

impl Fixture {
    fn refresh(&self) {
        refresh(&self.ui, &mut self.app.borrow_mut(), &self.snaps);
        mock_elapsed_time(Duration::from_millis(500));
    }

    fn click_header(&self, label: &str) {
        self.header(label).mock_single_click(Left);
        self.refresh();
    }

    fn header(&self, label: &str) -> ElementHandle {
        // The sidebar and the header can share a label; the header is in the list column.
        ElementHandle::find_by_accessible_label(&self.ui, label)
            .find(|e| e.absolute_position().x > 196.0 && e.accessible_description().is_some())
            .unwrap_or_else(|| panic!("missing header {label}"))
    }

    /// Ids as the list shows them, checked against the row model.
    fn ids(&self) -> Vec<u64> {
        let ids = self.app.borrow().visible.clone();
        let shown: Vec<u64> = self.ui.get_rows().iter().map(|r| r.id as u64).collect();
        assert_eq!(ids, shown);
        ids
    }

    fn select(&self, id: u64) {
        self.app.borrow_mut().selected = Some(id);
        self.refresh();
    }

    /// Top of the first row on screen and the number of rows; the tests scroll by a part of
    /// a row, so that every other scroll position has another top.
    fn first_row(&self) -> (f32, usize) {
        let rows: Vec<_> = ElementHandle::find_by_element_id(&self.ui, "AppWindow::rta").collect();
        (rows[0].absolute_position().y, rows.len())
    }
}

#[test]
fn headers_sort_reverse_and_show_the_direction() {
    let f = fixture(5);
    assert_eq!(
        f.ids(),
        [1, 2, 3, 4, 5],
        "the default is the order of adding"
    );
    assert_eq!(f.ui.get_sort_column(), -1);
    assert_eq!(f.header("Name").accessible_description().unwrap(), "");
    f.click_header("Name");
    assert_eq!(f.ids(), [1, 2, 3, 4, 5]);
    assert_eq!(
        f.header("Name").accessible_description().unwrap(),
        "Sorted ascending"
    );
    f.click_header("Name");
    assert_eq!(f.ids(), [5, 4, 3, 2, 1]);
    assert_eq!(
        f.header("Name").accessible_description().unwrap(),
        "Sorted descending"
    );
    // Running (1-3) come before paused (5) and completed (4); equal rows keep their places.
    f.click_header("Status");
    assert_eq!(f.ids(), [3, 2, 1, 5, 4]);
    assert_eq!(f.header("Name").accessible_description().unwrap(), "");
    f.ui.invoke_sort_clicked(-1);
    f.refresh();
    assert_eq!(f.ids(), [1, 2, 3, 4, 5]);
}

#[test]
fn headers_sort_from_the_keyboard() {
    let f = fixture(3);
    f.header("Size").mock_single_click(Left);
    f.refresh();
    assert_eq!(
        (f.ui.get_sort_column(), f.ui.get_sort_descending()),
        (1, false)
    );
    // Tab reaches the header cells one after the other.
    let sorted = f.app.clone();
    let press = |key: Key| {
        f.ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        f.ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    };
    let mut reached = vec![];
    for _ in 0..40 {
        press(Key::Tab);
        let before = sorted.borrow().sort;
        press(Key::Return);
        let after = sorted.borrow().sort;
        if after != before {
            reached.push(after.index());
        }
        // The list menu on the way opened; leave it.
        press(Key::Escape);
        if reached.len() == 7 {
            break;
        }
    }
    assert_eq!(reached, [0, 1, 2, 3, 4, 5, 6]);
}

#[test]
fn rows_do_not_jitter_while_the_shown_speed_is_equal() {
    let mut f = fixture(4);
    for (s, speed) in f
        .snaps
        .iter_mut()
        .zip([5_000_000.0, 5_000_100.0, 9_000_000.0])
    {
        s.speed = speed;
    }
    f.click_header("Speed");
    assert_eq!(f.ids(), [1, 2, 3, 4], "a row without a speed is last");
    // 1 and 2 swap their real speeds, but both still show 4.8 MB/s.
    for step in 0..6 {
        f.snaps[0].speed = 5_000_000.0 + f64::from(step % 2) * 200.0;
        f.refresh();
        assert_eq!(f.ids(), [1, 2, 3, 4]);
    }
    f.snaps[0].speed = 20_000_000.0;
    f.refresh();
    assert_eq!(
        f.ids(),
        [2, 3, 1, 4],
        "a visible difference does move the row"
    );
    // Back to an equal speed: the last order on screen decides, not the order of adding.
    f.snaps[0].speed = 5_000_000.0;
    f.snaps[2].speed = 5_000_000.0;
    f.refresh();
    assert_eq!(f.ids(), [2, 3, 1, 4]);
    f.click_header("Speed");
    assert_eq!(
        f.ids(),
        [2, 3, 1, 4],
        "reversing keeps equal rows and empty cells in place"
    );
}

#[test]
fn selection_filter_and_search_work_on_the_sorted_order() {
    let mut f = fixture(10);
    f.click_header("Name");
    f.click_header("Name");
    assert_eq!(f.ids(), [10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
    f.select(9);
    assert_eq!(f.ui.get_selected_row(), 1);
    assert!(f.ui.get_rows().row_data(1).unwrap().selected);
    select_relative(&mut f.app.borrow_mut(), 1);
    f.refresh();
    assert_eq!(f.app.borrow().selected, Some(8), "Down follows the screen");
    assert_eq!(f.ui.get_d_name(), "Synthetic-0008.bin");
    // Completed only; 5 and 10 are paused, 1 to 3 are running.
    f.app.borrow_mut().filter = 2;
    f.refresh();
    assert_eq!(f.ids(), [9, 8, 7, 6, 4]);
    f.app.borrow_mut().search = "0007".into();
    f.refresh();
    assert_eq!(f.ids(), [7]);
    assert_eq!(
        f.app.borrow().selected,
        None,
        "a hidden row is not selected"
    );
    assert!(!f.ui.get_has_selection());
    f.app.borrow_mut().search.clear();
    f.app.borrow_mut().filter = 0;
    f.refresh();
    assert_eq!(f.ids(), [10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
    // A removed download leaves, a new one takes its sorted place.
    let mut added = f.snaps.remove(4);
    added.id = 99;
    added.name = "Synthetic-0005b.bin".into();
    f.snaps.push(added);
    f.refresh();
    assert_eq!(f.ids(), [10, 9, 8, 7, 6, 99, 4, 3, 2, 1]);
}

#[test]
fn reordering_keeps_the_scroll_position_and_keyboard_selection_is_revealed() {
    let mut f = fixture(200);
    f.select(1);
    f.click_header("Speed");
    let (top, _) = f.first_row();
    // The selected download gets slower than the others and drops behind them.
    f.snaps[1].speed = 1_000_000.0;
    f.snaps[2].speed = 2_000_000.0;
    f.snaps[0].speed = 3_000_000.0;
    f.refresh();
    f.snaps[0].status = Status::Paused;
    f.snaps[0].speed = 0.0;
    f.refresh();
    assert!(f.ui.get_selected_row() >= 2);
    // Scroll to the end: the selection leaves the screen and must not pull the list back.
    let scroll = |delta_y| {
        f.ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(600.0, 250.0),
            delta_x: 0.0,
            delta_y,
        });
        mock_elapsed_time(Duration::from_millis(500));
    };
    scroll(-3000.0);
    scroll(-55.0);
    let scrolled = f.first_row();
    assert_ne!(scrolled.0, top);
    for step in 1..5 {
        f.snaps[0].status = Status::Downloading;
        f.snaps[0].speed = f64::from(step) * 700_000.0;
        f.refresh();
        assert_eq!(f.first_row(), scrolled, "the list moved on its own");
    }
    select_relative(&mut f.app.borrow_mut(), 1);
    f.refresh();
    assert_ne!(
        f.first_row(),
        scrolled,
        "a keyboard move must be brought into view"
    );
}

#[test]
fn unchanged_downloads_leave_the_row_cache_alone() {
    let f = fixture(3);
    let mut rows = crate::rows::RowCache::default();
    assert!(rows.update(&f.snaps, ""));
    assert!(!rows.update(&f.snaps, ""), "nothing changed");
    let mut snaps = f.snaps.clone();
    snaps[0]
        .log
        .push("a new log line is not part of the row".into());
    assert!(!rows.update(&snaps, ""));
    snaps[0].downloaded += 1_000_000;
    assert!(rows.update(&snaps, ""));
    assert!(rows.update(&snaps, "other search"));
    assert!(!rows.update(&snaps, "other search"));
    snaps.swap(0, 1);
    assert!(
        rows.update(&snaps, "other search"),
        "another order of downloads"
    );
}

#[test]
fn a_new_language_rewrites_the_text_made_in_rust() {
    let f = fixture(3);
    f.select(1);
    assert_eq!(f.ui.get_status_line(), "3 downloads, 3 active");
    f.ui.set_d_limit("123".into());
    apply_lang("zh_TW");
    f.app.borrow_mut().shown.language_changed();
    f.refresh();
    assert_ne!(f.ui.get_status_line(), "3 downloads, 3 active");
    assert_eq!(f.ui.get_d_limit(), "123", "typed but not applied yet");
}

#[test]
fn queue_files_are_reachable_with_and_without_downloads_in_every_language() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.show().unwrap();
    ui.window().set_size(slint::LogicalSize::new(760.0, 480.0));
    let calls = Rc::new(std::cell::Cell::new(0));
    let seen = calls.clone();
    ui.on_import_queue(move || seen.set(seen.get() + 1));
    for (lang, import, menu) in [
        ("en", "Import download list…", "List menu"),
        ("zh_TW", "匯入下載清單…", "清單選單"),
        ("zh_CN", "导入下载列表…", "列表菜单"),
        ("ja", "リストをインポート…", "リストメニュー"),
        ("ko", "목록 가져오기…", "목록 메뉴"),
        ("es", "Importar lista…", "Menú de la lista"),
        ("de", "Liste importieren…", "Listenmenü"),
        ("fr", "Importer une liste…", "Menu de la liste"),
    ] {
        apply_lang(lang);
        let find = |label: &str| {
            let e = ElementHandle::find_by_accessible_label(&ui, label).next();
            let e = e.unwrap_or_else(|| panic!("{lang}: missing {label}"));
            let (p, s) = (e.absolute_position(), e.size());
            assert!(
                s.width > 0.0 && p.x >= 196.0 && p.x + s.width <= 760.5 && p.y + s.height <= 480.5,
                "{lang}: {label} at {p:?} size {s:?}"
            );
            e
        };
        ui.set_counts(ModelRc::new(VecModel::from(vec![0; 10])));
        find(import).mock_single_click(Left);
        ui.set_counts(ModelRc::new(VecModel::from(vec![1; 10])));
        find(menu);
    }
    assert_eq!(calls.get(), 8);
}
