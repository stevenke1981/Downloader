//! Presentation state shared by the main and compact windows.
use super::*;
use crate::rows::RowCache;
use crate::sort::Sort;
use crate::window_state::show_compact;
use dlcore::util::human_size;

/// List models that live as long as the windows. They are updated in place so
/// ListView rows are only re-created when the list actually changes.
pub(super) struct Models {
    pub(super) rows: Rc<VecModel<Row>>,
    pub(super) compact_rows: Rc<VecModel<Row>>,
    pub(super) counts: Rc<VecModel<i32>>,
    pub(super) segments: Rc<VecModel<SegBar>>,
}

/// What the windows show now, so that a refresh only touches what changed.
#[derive(Default)]
pub(super) struct Shown {
    rows: RowCache,
    list: Option<ListKey>,
    /// Row of the selected download in the visible list.
    selected_row: Option<usize>,
    /// Total and active downloads in the status line.
    totals: Option<(usize, i32)>,
    speed: Option<u64>,
    details: Option<Snapshot>,
    /// Download whose limit and priority were last put in the details form.
    form: Option<u64>,
    /// The compact window's rows are older than the cached ones.
    compact_stale: bool,
}

impl Shown {
    /// The status line and the details hold translated text; write them again.
    pub(super) fn language_changed(&mut self) {
        self.totals = None;
        self.details = None;
    }
}

/// Everything besides the rows that decides what the list shows.
#[derive(Clone, Copy, PartialEq)]
struct ListKey {
    filter: i32,
    sort: Sort,
    selected: Option<u64>,
}

impl Models {
    pub(super) fn new() -> Self {
        Self {
            rows: Rc::new(VecModel::from(Vec::new())),
            compact_rows: Rc::new(VecModel::from(Vec::new())),
            counts: Rc::new(VecModel::from(vec![0; 10])),
            segments: Rc::new(VecModel::from(Vec::new())),
        }
    }
}

impl Models {
    pub(super) fn bind(&self, ui: &AppWindow, compact: &CompactWindow) {
        ui.set_rows(ModelRc::from(self.rows.clone()));
        ui.set_counts(ModelRc::from(self.counts.clone()));
        ui.set_d_segs(ModelRc::from(self.segments.clone()));
        compact.set_rows(ModelRc::from(self.compact_rows.clone()));
    }
}

/// Makes `model` equal to `items`. Changed rows are replaced in place, surplus rows
/// are removed from the tail and new rows are appended, so unchanged rows are not touched.
pub(super) fn sync_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, items: Vec<T>) {
    let shared = model.row_count().min(items.len());
    for (i, item) in items.iter().enumerate().take(shared) {
        if model.row_data(i).as_ref() != Some(item) {
            model.set_row_data(i, item.clone());
        }
    }
    while model.row_count() > items.len() {
        model.remove(model.row_count() - 1);
    }
    for item in items.into_iter().skip(shared) {
        model.push(item);
    }
}

/// Copies the compact window's summary and rows from the state of the last refresh.
pub(super) fn sync_compact(ui: &AppWindow, compact: &CompactWindow, app: &mut App) {
    compact.set_total_speed(ui.get_total_speed());
    compact.set_status_line(ui.get_status_line());
    if std::mem::take(&mut app.shown.compact_stale) {
        sync_model(
            &app.models.compact_rows,
            app.shown.rows.all().cloned().collect(),
        );
    }
}

/// Shows the compact window with rows taken now, not left stale until the next timer tick.
pub(super) fn open_compact(ui: &AppWindow, compact: &CompactWindow, app: &RefCell<App>) {
    show_compact(ui, compact);
    let mut a = app.borrow_mut();
    refresh_now(ui, &mut a);
    sync_compact(ui, compact, &mut a);
}

fn matches_filter(s: &Snapshot, f: i32) -> bool {
    match f {
        0 => true,
        1 => matches!(
            s.status,
            Status::Downloading | Status::Queued | Status::Verifying
        ),
        2 => s.status == Status::Completed,
        c => s.category.index() == c - 3,
    }
}

/// Case-insensitive substring match on the file name or the URL. A blank query
/// matches every download.
pub(super) fn matches_search(s: &Snapshot, query: &str) -> bool {
    let needle = query.trim();
    if needle.is_empty() {
        return true;
    }
    let needle = needle.to_lowercase();
    s.name.to_lowercase().contains(&needle) || s.url.to_lowercase().contains(&needle)
}

pub(super) fn kbs(bps: u64) -> String {
    (bps / 1024).to_string()
}
pub(super) fn parse_kbs(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.is_empty() {
        return Some(0);
    }
    s.parse::<f64>()
        .ok()
        .filter(|v| *v >= 0.0)
        .map(|v| (v * 1024.0) as u64)
}

pub(super) fn verify_index(s: &Snapshot) -> i32 {
    use dlcore::VerifyState::*;
    match s.verification.as_ref().map(|v| v.state) {
        Some(Verifying) => 0,
        Some(Verified) => 1,
        Some(Failed) => 2,
        Some(NoChecksum) => 3,
        Some(Unverified) => 4,
        None => -1,
    }
}

/// Refreshes every view from one snapshot taken by the caller. It runs twice a second, so
/// each part returns early when what it shows has not changed.
pub(super) fn refresh(ui: &AppWindow, app: &mut App, snaps: &[Snapshot]) {
    let rows_changed = app.shown.rows.update(snaps, &app.search);
    app.shown.compact_stale |= rows_changed;
    refresh_list(ui, app, snaps, rows_changed);
    refresh_totals(ui, app, snaps, rows_changed);
    let selected = app
        .selected
        .and_then(|id| snaps.iter().find(|s| s.id == id));
    ui.set_has_selection(selected.is_some());
    ui.set_sel_can_start(
        selected.is_some_and(|s| matches!(s.status, Status::Paused | Status::Error)),
    );
    ui.set_sel_can_pause(
        selected.is_some_and(|s| matches!(s.status, Status::Downloading | Status::Queued)),
    );
    refresh_details(ui, app, selected);
}

fn refresh_list(ui: &AppWindow, app: &mut App, snaps: &[Snapshot], rows_changed: bool) {
    let key = |app: &App| ListKey {
        filter: app.filter,
        sort: app.sort,
        selected: app.selected,
    };
    if !rows_changed && app.shown.list == Some(key(app)) {
        return;
    }
    // Sidebar counts stay unfiltered; only the list follows the search.
    if rows_changed {
        let mut counts = vec![snaps.len() as i32, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        for s in snaps {
            if matches_filter(s, 1) {
                counts[1] += 1;
            }
            if s.status == Status::Completed {
                counts[2] += 1;
            }
            counts[3 + s.category.index() as usize] += 1;
        }
        sync_model(&app.models.counts, counts);
    }
    let filter = app.filter;
    let visible = app
        .shown
        .rows
        .visible(app.sort, |i| matches_filter(&snaps[i], filter));
    let previous_len = app.visible.len();
    app.visible = visible.iter().map(|&i| app.shown.rows.id(i)).collect();
    // A selection that is gone or hidden by the filter or search must not stay actionable.
    let selected_row = app
        .selected
        .and_then(|id| app.visible.iter().position(|&v| v == id));
    if selected_row.is_none() {
        app.selected = None;
    }
    let rows = visible
        .iter()
        .enumerate()
        .map(|(i, &index)| Row {
            selected: Some(i) == selected_row,
            ..app.shown.rows.row(index).clone()
        })
        .collect();
    sync_model(&app.models.rows, rows);
    ui.set_sort_column(app.sort.index());
    ui.set_sort_descending(app.sort.descending);
    ui.set_selected_row(selected_row.map_or(-1, |i| i as i32));

    // Keep the selection in view when the user or a new set of rows moved it, but leave the
    // scroll position alone when it only changed places because the sorted values did.
    let key = key(app);
    let user_moved = app.shown.list.replace(key) != Some(key);
    let row_moved = std::mem::replace(&mut app.shown.selected_row, selected_row) != selected_row;
    if user_moved || (row_moved && previous_len != app.visible.len()) {
        ui.set_reveal_request(ui.get_reveal_request().wrapping_add(1));
    }
}

fn refresh_totals(ui: &AppWindow, app: &mut App, snaps: &[Snapshot], rows_changed: bool) {
    let speed = snaps.iter().map(|s| s.speed).sum::<f64>() as u64;
    if app.shown.speed.replace(speed) != Some(speed) {
        ui.set_total_speed(format!("{}/s", human_size(speed)).into());
    }
    if rows_changed || app.shown.totals.is_none() {
        let active = snaps.iter().filter(|s| matches_filter(s, 1)).count() as i32;
        let totals = (snaps.len(), active);
        if app.shown.totals.replace(totals) != Some(totals) {
            let tr = ui.global::<Tr>();
            ui.set_status_line(tr.invoke_status_line(snaps.len() as i32, active));
        }
    }
}

/// Whether the details of `a` and `b` look the same.
fn same_details(a: &Snapshot, b: &Snapshot) -> bool {
    let numbers = |s: &Snapshot| {
        (
            (s.id, s.total, s.downloaded, s.status, s.resumable),
            (s.connections, s.active_connections, s.verify_progress),
        )
    };
    numbers(a) == numbers(b)
        && a.name == b.name
        && a.url == b.url
        && a.path == b.path
        && a.error == b.error
        && a.segments == b.segments
        && a.verification == b.verification
        && a.log == b.log
}

fn refresh_details(ui: &AppWindow, app: &mut App, selected: Option<&Snapshot>) {
    let Some(s) = selected else {
        app.shown.form = None;
        if app.shown.details.take().is_some() {
            ui.set_d_log("".into());
            ui.set_d_completed(false);
        }
        return;
    };
    let shown = app.shown.details.as_ref();
    if shown.is_some_and(|shown| same_details(shown, s)) {
        return;
    }
    let tr = ui.global::<Tr>();
    if shown.is_none_or(|shown| shown.log != s.log) {
        ui.set_d_log(s.log.join("\n").into());
    }
    // The fields of the form belong to the user until another download is selected.
    if app.shown.form.replace(s.id) != Some(s.id) {
        ui.set_d_limit(kbs(s.speed_limit).into());
        ui.set_d_priority(s.priority.clamp(-1, 1) + 1);
    }
    ui.set_d_name(s.name.clone().into());
    ui.set_d_url(s.url.clone().into());
    ui.set_d_path(s.path.display().to_string().into());
    ui.set_d_size(
        match s.total {
            Some(n) => format!("{} / {}", human_size(s.downloaded), human_size(n)),
            None => format!("{} / {}", human_size(s.downloaded), tr.invoke_unknown()),
        }
        .into(),
    );
    ui.set_d_resume(tr.invoke_yes_no(s.resumable));
    ui.set_d_conns(format!("{} / {}", s.active_connections, s.connections).into());
    ui.set_d_error(s.error.clone().unwrap_or_default().into());
    ui.set_d_completed(s.status == Status::Completed);
    sync_model(&app.models.segments, segment_bars(s));
    let v = s.verification.clone().unwrap_or_default();
    ui.set_d_verify(verify_index(s));
    ui.set_d_verify_progress(s.verify_progress);
    ui.set_d_algo(v.algo.map(|a| a.name()).unwrap_or("").into());
    ui.set_d_expected(v.expected.into());
    ui.set_d_actual(v.actual.into());
    ui.set_d_source(v.source.into());
    ui.set_d_signature(v.signature.unwrap_or_default().into());
    ui.set_d_verify_note(v.note.into());
    app.shown.details = Some(s.clone());
}

fn segment_bars(s: &Snapshot) -> Vec<SegBar> {
    let total = s.total.unwrap_or(0).max(1) as f32;
    if s.total.is_some() {
        s.segments
            .iter()
            .map(|&(a, p, e)| SegBar {
                x: a as f32 / total,
                w: (e.saturating_sub(a)) as f32 / total,
                done: if e > a {
                    (p - a) as f32 / (e - a) as f32
                } else {
                    1.0
                },
            })
            .collect()
    } else {
        vec![SegBar {
            x: 0.0,
            w: 1.0,
            done: if s.status == Status::Completed {
                1.0
            } else {
                0.0
            },
        }]
    }
}

/// For callbacks that change state and do not already hold a snapshot.
pub(super) fn refresh_now(ui: &AppWindow, app: &mut App) {
    let snaps = app.mgr().snapshots();
    refresh(ui, app, &snaps);
}
