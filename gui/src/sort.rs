//! Column sorting of the download list. Keys are read back from the text in the row, so two
//! downloads that look the same compare as equal and keep their places while speeds change.
use crate::Row;
use std::cmp::Ordering;

/// Sortable columns, numbered as the header cells in `app.slint`.
const COLUMNS: [Column; 7] = [
    Column::Name,
    Column::Size,
    Column::Progress,
    Column::Speed,
    Column::TimeLeft,
    Column::Status,
    Column::Integrity,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Column {
    Name,
    Size,
    Progress,
    Speed,
    TimeLeft,
    Status,
    Integrity,
}

/// The list order. The default (no column) is the order in which downloads were added.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Sort {
    pub(super) column: Option<Column>,
    pub(super) descending: bool,
}

impl Sort {
    /// The order after a click on header `index`: the current column is reversed, another
    /// one starts ascending, and an index without a column restores the default order.
    pub(super) fn clicked(self, index: i32) -> Self {
        let column = usize::try_from(index)
            .ok()
            .and_then(|i| COLUMNS.get(i).copied());
        Self {
            column,
            descending: column.is_some() && column == self.column && !self.descending,
        }
    }

    /// Header index for the window, -1 for the default order.
    pub(super) fn index(self) -> i32 {
        self.column
            .and_then(|column| COLUMNS.iter().position(|c| *c == column))
            .map_or(-1, |i| i as i32)
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Key<'a> {
    Text(&'a str),
    Number(u64),
}

/// Sort key of one row; `None` when the column shows nothing for it. `name` is the
/// lowercase name.
pub(super) fn key<'a>(column: Column, row: &Row, name: &'a str) -> Option<Key<'a>> {
    let number = match column {
        Column::Name => return Some(Key::Text(name)),
        Column::Size => size(&row.size),
        Column::Progress if row.progress_text.is_empty() => {
            // Finished without ever having a known size: the bar is full.
            (row.progress >= 1.0).then_some(100)
        }
        Column::Progress => row.progress_text.trim_end_matches('%').parse().ok(),
        Column::Speed => size(row.speed.trim_end_matches("/s")),
        Column::TimeLeft => time(&row.eta),
        Column::Status => Some(row.status as u64),
        Column::Integrity => u64::try_from(row.verify).ok().map(|state| {
            let percent = if state == 0 { row.verify_progress } else { 0.0 };
            state * 1000 + (percent * 100.0).round() as u64
        }),
    };
    number.map(Key::Number)
}

/// Order of two keys. Rows without a value stay at the end in both directions.
pub(super) fn compare(a: &Option<Key>, b: &Option<Key>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) if descending => b.cmp(a),
        (Some(a), Some(b)) => a.cmp(b),
        (a, b) => b.is_some().cmp(&a.is_some()),
    }
}

/// `human_size` text as a number that grows with the size: the unit first, then tenths.
fn size(text: &str) -> Option<u64> {
    let (value, unit) = text.split_once(' ')?;
    let unit = ["B", "KB", "MB", "GB", "TB"]
        .iter()
        .position(|u| *u == unit)? as u64;
    let tenths = (value.parse::<f64>().ok()? * 10.0).round() as u64;
    Some(unit * 1_000_000_000_000 + tenths)
}

/// `human_eta` text ("3:07", "1:02:03" or "∞") in seconds.
fn time(text: &str) -> Option<u64> {
    if text == "∞" {
        return Some(u64::MAX);
    }
    text.split(':').try_fold(0, |total, part| {
        Some(total * 60 + part.parse::<u64>().ok()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dlcore::util::{human_eta, human_size};

    #[test]
    fn clicking_a_header_sorts_then_reverses_and_another_one_starts_ascending() {
        let sort = Sort::default();
        assert_eq!((sort.index(), sort.descending), (-1, false));
        let sort = sort.clicked(3);
        assert_eq!((sort.index(), sort.descending), (3, false));
        let sort = sort.clicked(3);
        assert_eq!((sort.index(), sort.descending), (3, true));
        let sort = sort.clicked(3);
        assert_eq!((sort.index(), sort.descending), (3, false));
        let sort = sort.clicked(3).clicked(0);
        assert_eq!((sort.index(), sort.descending), (0, false));
        assert_eq!(sort.clicked(-1), Sort::default());
        assert_eq!(sort.clicked(99), Sort::default());
    }

    #[test]
    fn size_keys_follow_the_shown_text() {
        let key = |bytes| size(&human_size(bytes)).unwrap();
        let ascending = [0, 1, 999, 1024, 1500, 900 * 1024, 5 << 20, 3 << 30, 7 << 40];
        assert!(ascending.windows(2).all(|w| key(w[0]) < key(w[1])));
        // Both are shown as "1.0 MB".
        assert_eq!(key(1 << 20), key((1 << 20) + 2000));
        assert_eq!(size("—"), None);
        assert_eq!(size(""), None);
    }

    #[test]
    fn time_keys_follow_the_shown_text() {
        let key = |seconds| time(&human_eta(seconds)).unwrap();
        for seconds in [0, 59, 60, 3599, 3600, 359_999] {
            assert_eq!(key(seconds), seconds);
        }
        assert_eq!(key(400_000), u64::MAX, "shown as ∞");
        assert_eq!(time(""), None);
    }

    #[test]
    fn empty_cells_stay_last_in_both_directions() {
        let (one, two) = (Some(Key::Number(1)), Some(Key::Number(2)));
        assert_eq!(compare(&one, &two, false), Ordering::Less);
        assert_eq!(compare(&one, &two, true), Ordering::Greater);
        for descending in [false, true] {
            assert_eq!(compare(&one, &None, descending), Ordering::Less);
            assert_eq!(compare(&None, &one, descending), Ordering::Greater);
            assert_eq!(compare(&None, &None, descending), Ordering::Equal);
        }
    }
}
