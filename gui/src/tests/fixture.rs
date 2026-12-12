//! Native screenshots of the main window.
use super::*;
use crate::actions::show_notice;
// Runs only when explicitly selected for native screenshots.
// It renders the real AppWindow with synthetic data, without a Manager,
// clipboard, private history, download, or simulated native mouse input.
// Like `select_renderer`, but the window never takes the keyboard focus, so a local
// screenshot does not interrupt whoever is using the computer.
fn select_fixture_renderer() {
    #[cfg(windows)]
    {
        use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
        slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name("skia".into())
            .with_winit_window_attributes_hook(|w| w.with_active(false).with_skip_taskbar(true))
            .select()
            .unwrap();
    }
    #[cfg(not(windows))]
    select_renderer();
}

pub(super) fn render() {
    let snapshot_path = std::env::var_os("DOWNLOADER_UI_SNAPSHOT");
    assert!(
        snapshot_path.is_some() || std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true"),
        "set DOWNLOADER_UI_SNAPSHOT for an explicit local native screenshot"
    );
    let scene = std::env::var("DOWNLOADER_UI_FIXTURE").unwrap();
    assert!(matches!(
        scene.as_str(),
        "details"
            | "settings"
            | "details-scrolled"
            | "settings-scrolled"
            | "settings-browser"
            | "settings-downloads"
            | "settings-general"
            | "empty"
            | "list"
            | "list-menu"
            | "list-row-menu"
    ));
    assert!(
        !scene.ends_with("-menu") || std::env::var_os("SLINT_NO_MUDA").is_some(),
        "set SLINT_NO_MUDA: a native menu is not in the snapshot and blocks until it is closed"
    );
    select_fixture_renderer();
    let ui = AppWindow::new().unwrap();
    apply_lang("zh_TW");
    set_languages_model(&ui);
    ui.set_tray_available(true);
    ui.set_has_selection(scene != "empty" && !scene.starts_with("list"));
    ui.set_d_name("自製測試資料 fixture with spaces.txt".into());
    ui.set_d_path("C:\\fixture\\自製測試資料 fixture with spaces.txt".into());
    ui.set_d_url("http://127.0.0.1/fixture.txt".into());
    ui.set_d_size("256 KiB".into());
    ui.set_d_conns("4".into());
    ui.set_d_resume("Yes".into());
    ui.set_d_verify(1);
    ui.set_d_algo("SHA-256".into());
    ui.set_d_expected("0123456789abcdef".repeat(4).into());
    ui.set_d_actual("0123456789abcdef".repeat(4).into());
    ui.set_d_limit("0".into());
    ui.set_total_speed("0 B/s".into());
    ui.set_status_line(if scene == "empty" {
        "0 個下載，0 個進行中（自製測試資料）".into()
    } else {
        "1 個下載，0 個進行中（自製測試資料）".into()
    });
    let rows = if scene == "empty" {
        vec![]
    } else if scene.starts_with("list") {
        list_rows()
    } else {
        vec![Row {
            name: "自製測試資料 fixture with spaces.txt".into(),
            size: "256 KiB".into(),
            progress: 1.0,
            progress_text: "100%".into(),
            status: 4,
            selected: true,
            verify: 1,
            ..Default::default()
        }]
    };
    ui.set_counts(ModelRc::new(VecModel::from(vec![rows.len() as i32; 10])));
    ui.set_rows(ModelRc::new(VecModel::from(rows)));
    if scene.starts_with("list") {
        set_counts(&ui, [7, 4, 1, 1, 3, 1, 0, 1, 1, 0]);
        // Sorted by speed, fastest first, with the notice of an import.
        ui.set_sort_column(3);
        ui.set_sort_descending(true);
        ui.set_sel_can_pause(true);
        ui.set_total_speed("7.4 MB/s".into());
        show_notice(&ui, ui.global::<Tr>().invoke_queue_imported(12, 3), false);
    }
    ui.set_set_open(scene.starts_with("settings"));
    ui.set_s_tab(match scene.as_str() {
        "settings-browser" => 2,
        "settings-downloads" | "settings-scrolled" => 1,
        _ => 0,
    });
    ui.set_s_folder("C:\\fixture\\下載資料夾".into());
    ui.set_browser_status(ui.global::<Tr>().invoke_browser_host_ready());
    ui.set_browser_folder("C:\\fixture\\Downloader\\extension".into());
    ui.set_browser_message(ui.global::<Tr>().invoke_browser_path_copied());
    ui.window().set_size(if scene.starts_with("list") {
        slint::LogicalSize::new(1060.0, 560.0)
    } else {
        slint::LogicalSize::new(760.0, 480.0)
    });
    ui.show().unwrap();
    schedule_initial_placement(&ui);
    if scene.ends_with("-scrolled") {
        let weak = ui.as_weak();
        let position = if scene.starts_with("settings") {
            slint::LogicalPosition::new(673.0, 240.0)
        } else {
            slint::LogicalPosition::new(753.0, 358.0)
        };
        slint::Timer::single_shot(Duration::from_millis(500), move || {
            if let Some(ui) = weak.upgrade() {
                // Internal widget event, not OS/native mouse automation.
                ui.window()
                    .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                        position,
                        delta_x: 0.0,
                        delta_y: -2000.0,
                    });
            }
        });
    }
    if scene.ends_with("-menu") {
        let weak = ui.as_weak();
        let row = scene == "list-row-menu";
        slint::Timer::single_shot(Duration::from_millis(400), move || {
            use i_slint_backend_testing::ElementHandle;
            use slint::platform::{PointerEventButton, WindowEvent};
            let Some(ui) = weak.upgrade() else { return };
            let (target, button) = if row {
                let mut rows = ElementHandle::find_by_element_id(&ui, "AppWindow::rta");
                (rows.nth(1), PointerEventButton::Right)
            } else {
                let menu = ElementHandle::find_by_accessible_label(&ui, "清單選單").next();
                (menu, PointerEventButton::Left)
            };
            let target = target.expect("menu target");
            let (p, s) = (target.absolute_position(), target.size());
            let position = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
            // Internal widget events, not OS/native mouse automation.
            for event in [
                WindowEvent::PointerMoved { position },
                WindowEvent::PointerPressed { position, button },
                WindowEvent::PointerReleased { position, button },
            ] {
                ui.window().dispatch_event(event);
            }
        });
    }
    if let Some(path) = snapshot_path {
        let weak = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(800), move || {
            use std::io::Write;
            let ui = weak.upgrade().expect("fixture window is alive");
            let snapshot = ui.window().take_snapshot().expect("native window snapshot");
            let mut file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
            write!(
                file,
                "P6\n{} {}\n255\n",
                snapshot.width(),
                snapshot.height()
            )
            .unwrap();
            for pixel in snapshot.as_slice() {
                file.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
            }
            file.flush().unwrap();
            let _ = slint::quit_event_loop();
        });
    }
    // Bound the fixture lifetime even if the screenshot helper fails.
    slint::Timer::single_shot(Duration::from_secs(30), || {
        let _ = slint::quit_event_loop();
    });
    slint::run_event_loop_until_quit().unwrap();
}

fn list_rows() -> Vec<Row> {
    let row = |name: &str, size: &str, percent: i32, speed: &str, eta: &str, status, verify| Row {
        name: name.into(),
        size: size.into(),
        progress: percent as f32 / 100.0,
        progress_text: format!("{percent}%").into(),
        speed: speed.into(),
        eta: eta.into(),
        status,
        category: status,
        verify,
        ..Default::default()
    };
    vec![
        row(
            "系統映像 fixture.iso",
            "4.3 GB",
            41,
            "5.2 MB/s",
            "8:19",
            1,
            -1,
        ),
        row(
            "fixture-archive.zip",
            "812.0 MB",
            77,
            "1.8 MB/s",
            "1:43",
            1,
            -1,
        ),
        row(
            "lecture-notes.pdf",
            "24.6 MB",
            12,
            "420.0 KB/s",
            "0:52",
            1,
            -1,
        ),
        row("自製測試影片.mp4", "1.1 GB", 63, "", "", 2, -1),
        row("setup-fixture.exe", "96.4 MB", 100, "", "", 4, 1),
        row("missing.bin", "10.0 MB", 3, "", "", 5, 2),
        row("waiting.flac", "—", 0, "", "", 0, -1),
    ]
}
