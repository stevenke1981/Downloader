//! One cached list row per download. Building a row formats several strings, so a row is
//! rebuilt only when its download changed since the previous refresh.
use crate::Row;
use crate::sort::{self, Sort};
use crate::view::{matches_search, verify_index};
use dlcore::util::{human_eta, human_size};
use dlcore::{Category, Snapshot, Status};
use std::collections::{HashMap, HashSet};

/// The numbers a row is built from; with the name they decide whether it must be rebuilt.
type Numbers = (
    Option<u64>,
    u64,
    f64,
    Option<u64>,
    Status,
    Category,
    i32,
    f32,
);

fn numbers(s: &Snapshot) -> Numbers {
    (
        s.total,
        s.downloaded,
        s.speed,
        s.eta,
        s.status,
        s.category,
        verify_index(s),
        s.verify_progress,
    )
}

struct CachedRow {
    id: u64,
    name: String,
    name_key: String,
    numbers: Numbers,
    /// Whether the download matches the current search.
    found: bool,
    /// Never marked as selected; the list adds that when it shows the row.
    row: Row,
}

impl CachedRow {
    fn new(s: &Snapshot, search: &str) -> Self {
        Self {
            id: s.id,
            name: s.name.clone(),
            name_key: s.name.to_lowercase(),
            numbers: numbers(s),
            found: matches_search(s, search),
            row: row_for(s),
        }
    }
}

/// Rows in the order of the snapshots they were built from.
#[derive(Default)]
pub(super) struct RowCache {
    rows: Vec<CachedRow>,
    search: String,
    /// Every download in list order, also while a filter hides some: rows that compare
    /// equal keep these places.
    order: Vec<u64>,
}

impl RowCache {
    /// Brings the rows up to date. True when a row or the set of downloads changed, so
    /// that false means there is nothing new to show.
    pub(super) fn update(&mut self, snaps: &[Snapshot], search: &str) -> bool {
        let same_ids = self.rows.len() == snaps.len()
            && self.rows.iter().zip(snaps).all(|(row, s)| row.id == s.id);
        if !same_ids {
            let mut old: HashMap<u64, CachedRow> =
                self.rows.drain(..).map(|row| (row.id, row)).collect();
            self.rows = snaps
                .iter()
                .map(|s| {
                    old.remove(&s.id)
                        .unwrap_or_else(|| CachedRow::new(s, &self.search))
                })
                .collect();
        }
        let mut changed = !same_ids;
        for (cached, s) in self.rows.iter_mut().zip(snaps) {
            let renamed = cached.name != s.name;
            if renamed {
                cached.name = s.name.clone();
                cached.name_key = s.name.to_lowercase();
                cached.found = matches_search(s, &self.search);
            }
            let numbers = numbers(s);
            if renamed || cached.numbers != numbers {
                cached.numbers = numbers;
                let row = row_for(s);
                if cached.row != row {
                    cached.row = row;
                    changed = true;
                }
            }
        }
        if self.search != search {
            self.search = search.to_owned();
            for (cached, s) in self.rows.iter_mut().zip(snaps) {
                cached.found = matches_search(s, search);
            }
            changed = true;
        }
        changed
    }

    /// Positions (in the snapshots and here) of the rows that pass the search and
    /// `filter`, sorted. Equal rows keep their previous order on screen.
    pub(super) fn visible(&mut self, sort: Sort, filter: impl Fn(usize) -> bool) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.rows.len()).collect();
        if let Some(column) = sort.column {
            let index: HashMap<u64, usize> = self
                .rows
                .iter()
                .enumerate()
                .map(|(i, row)| (row.id, i))
                .collect();
            order = self
                .order
                .iter()
                .filter_map(|id| index.get(id).copied())
                .collect();
            if order.len() < self.rows.len() {
                // New downloads start at the end.
                let placed: HashSet<usize> = order.iter().copied().collect();
                order.extend((0..self.rows.len()).filter(|i| !placed.contains(i)));
            }
            let keys: Vec<_> = self
                .rows
                .iter()
                .map(|cached| sort::key(column, &cached.row, &cached.name_key))
                .collect();
            order.sort_by(|&a, &b| sort::compare(&keys[a], &keys[b], sort.descending));
        }
        self.order = order.iter().map(|&i| self.rows[i].id).collect();
        order.retain(|&i| self.rows[i].found && filter(i));
        order
    }

    pub(super) fn id(&self, index: usize) -> u64 {
        self.rows[index].id
    }

    pub(super) fn row(&self, index: usize) -> &Row {
        &self.rows[index].row
    }

    /// Every row, in the order in which the downloads were added.
    pub(super) fn all(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().map(|cached| &cached.row)
    }
}

fn row_for(s: &Snapshot) -> Row {
    let progress = match s.total {
        Some(n) if n > 0 => s.downloaded as f32 / n as f32,
        _ if s.status == Status::Completed => 1.0,
        _ => 0.0,
    };
    Row {
        id: s.id as i32,
        name: s.name.clone().into(),
        size: s
            .total
            .map(human_size)
            .unwrap_or_else(|| {
                if s.downloaded > 0 {
                    human_size(s.downloaded)
                } else {
                    "—".into()
                }
            })
            .into(),
        progress,
        progress_text: if s.total.is_some() {
            format!("{:.0}%", progress * 100.0)
        } else {
            String::new()
        }
        .into(),
        speed: if s.status == Status::Downloading && s.speed > 0.0 {
            format!("{}/s", human_size(s.speed as u64))
        } else {
            String::new()
        }
        .into(),
        eta: s.eta.map(human_eta).unwrap_or_default().into(),
        status: s.status.index(),
        category: s.category.index(),
        selected: false,
        verify: verify_index(s),
        verify_progress: s.verify_progress,
    }
}
