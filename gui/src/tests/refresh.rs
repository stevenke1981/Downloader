//! Refresh cost and write-avoidance tests on synthetic snapshots (no network, no downloads).
use super::*;
use std::time::Instant;

/// `n` snapshots shaped like a long-lived list: mostly finished, some paused, the first
/// three running. Every one has a log and segments, as real downloads do.
pub(super) fn synthetic(mgr: &Manager, n: u64) -> Vec<Snapshot> {
    let id = mgr.add(NewDownload {
        url: "https://example.invalid/template.bin".into(),
        start: false,
        ..Default::default()
    });
    let template = mgr.snapshots().into_iter().find(|s| s.id == id).unwrap();
    (1..=n)
        .map(|i| {
            let total = 10_000_000 + i * 12_345;
            let mut s = template.clone();
            s.id = i;
            s.url = format!("https://example.invalid/files/{i}/Synthetic-{i:04}.bin");
            s.name = format!("Synthetic-{i:04}.bin");
            s.total = Some(total);
            s.downloaded = total / 2;
            s.status = match i {
                1..=3 => Status::Downloading,
                _ if i % 5 == 0 => Status::Paused,
                _ => Status::Completed,
            };
            if s.status == Status::Completed {
                s.downloaded = total;
            }
            s.segments = (0..16)
                .map(|k| {
                    (
                        k * total / 16,
                        k * total / 16 + total / 32,
                        (k + 1) * total / 16,
                    )
                })
                .collect();
            s.log = (0..40)
                .map(|k| format!("12:00:{k:02} log line {k}"))
                .collect();
            s
        })
        .collect()
}

#[test]
#[ignore = "indicative timing only; run with --nocapture"]
fn refresh_timing_with_1000_tasks() {
    i_slint_backend_testing::init_no_event_loop();
    let state = tempfile::tempdir().unwrap();
    let mgr = Manager::new(state.path());
    let mut snaps = synthetic(&mgr, 1000);
    let mut app = App {
        selected: Some(1),
        ..App::new(mgr)
    };
    let ui = AppWindow::new().unwrap();
    let compact = CompactWindow::new().unwrap();
    app.models.bind(&ui, &compact);
    ui.show().unwrap();
    refresh(&ui, &mut app, &snaps);
    let mut measure = |label: &str, search: &str, moving: bool| {
        app.search = search.into();
        refresh(&ui, &mut app, &snaps);
        let mut times: Vec<f64> = (0..200)
            .map(|_| {
                if moving {
                    for s in snaps.iter_mut().take(3) {
                        s.downloaded += 1024;
                        s.speed += 2048.0;
                        s.segments[0].1 += 1024;
                    }
                }
                let started = Instant::now();
                refresh(&ui, &mut app, &snaps);
                started.elapsed().as_secs_f64() * 1e6
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "refresh 1000 tasks, {label}: median {:.0} us, p90 {:.0} us",
            times[100], times[180]
        );
    };
    measure("idle", "", false);
    measure("3 downloading", "", true);
    measure("idle + search", "synthetic", false);
}

#[test]
fn idle_refresh_keeps_the_segment_model() {
    i_slint_backend_testing::init_no_event_loop();
    let state = tempfile::tempdir().unwrap();
    let mgr = Manager::new(state.path());
    let mut snaps = synthetic(&mgr, 5);
    let mut app = App {
        selected: Some(1),
        ..App::new(mgr)
    };
    let ui = AppWindow::new().unwrap();
    let compact = CompactWindow::new().unwrap();
    app.models.bind(&ui, &compact);
    refresh(&ui, &mut app, &snaps);
    let model = ui.get_d_segs();
    assert_eq!(model.row_count(), 16);
    let done = model.row_data(0).unwrap().done;
    refresh(&ui, &mut app, &snaps);
    assert!(
        ui.get_d_segs() == model,
        "an idle refresh replaced the model"
    );
    // Progress updates the same model in place.
    snaps[0].segments[0].1 += 100_000;
    refresh(&ui, &mut app, &snaps);
    assert!(ui.get_d_segs() == model);
    assert!(model.row_data(0).unwrap().done > done);
}
