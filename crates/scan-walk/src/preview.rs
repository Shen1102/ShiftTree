//! The live preview: running totals per top-level folder while a Walk Scan runs.
//!
//! Each folder directly under the scanned root gets one set of counters, which the
//! scan threads add to as they list its contents. A folder is finished when no
//! listing under it is still waiting or running.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// A folder directly under the scanned root.
    Folder,
    /// The files directly in the scanned root, together.
    LooseFiles,
    /// The folders past the row limit, together.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewRow {
    /// The folder's name; empty for `LooseFiles` and `Other`.
    pub name: String,
    pub kind: RowKind,
    pub on_disk: u64,
    pub logical: u64,
    pub files: u64,
    /// Every folder under it has been listed.
    pub done: bool,
}

#[derive(Debug, Default)]
pub struct LivePreview {
    /// Index 0 holds the loose files; folders follow in listing order.
    cells: OnceLock<Vec<Cell>>,
}

#[derive(Debug, Default)]
struct Cell {
    name: String,
    on_disk: AtomicU64,
    logical: AtomicU64,
    files: AtomicU64,
    /// Listings under this folder still to finish.
    pending: AtomicU64,
}

/// Where a listed item's sizes go: the loose-files cell or a top-level folder's.
pub(crate) type Bucket = u32;
pub(crate) const LOOSE: Bucket = 0;

impl LivePreview {
    /// Sets up one cell per top-level folder (`folders` in listing order). Folder
    /// number `i` in that list goes in bucket `i + 1`.
    pub(crate) fn start(&self, folders: Vec<String>) {
        let cells = std::iter::once(String::new())
            .chain(folders)
            .map(|name| Cell {
                name,
                ..Cell::default()
            })
            .collect();
        let _ = self.cells.set(cells);
    }

    fn cell(&self, bucket: Bucket) -> Option<&Cell> {
        self.cells.get()?.get(bucket as usize)
    }

    pub(crate) fn add_file(&self, bucket: Bucket, on_disk: u64, logical: u64) {
        if let Some(c) = self.cell(bucket) {
            c.on_disk.fetch_add(on_disk, Ordering::Relaxed);
            c.logical.fetch_add(logical, Ordering::Relaxed);
            c.files.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// A listing under `bucket` is about to be queued.
    pub(crate) fn open(&self, bucket: Bucket) {
        if let Some(c) = self.cell(bucket) {
            c.pending.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// A listing under `bucket` has finished (or failed), and queued its own children.
    pub(crate) fn close(&self, bucket: Bucket) {
        if let Some(c) = self.cell(bucket) {
            c.pending.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// The rows to show: at most `max` folders, largest first, then the loose files,
    /// then "Other" for the rest. Empty until the root has been listed.
    pub fn rows(&self, max: usize) -> Vec<PreviewRow> {
        let Some(cells) = self.cells.get() else {
            return Vec::new();
        };
        let rows = cells
            .iter()
            .enumerate()
            .map(|(i, c)| PreviewRow {
                name: c.name.clone(),
                kind: if i == LOOSE as usize {
                    RowKind::LooseFiles
                } else {
                    RowKind::Folder
                },
                on_disk: c.on_disk.load(Ordering::Relaxed),
                logical: c.logical.load(Ordering::Relaxed),
                files: c.files.load(Ordering::Relaxed),
                done: c.pending.load(Ordering::Acquire) == 0,
            })
            .filter(|r| r.kind == RowKind::Folder || r.files > 0)
            .collect();
        fold_rows(rows, max)
    }
}

/// The `max` largest folder rows (by Size on Disk), then any loose-files row, then
/// one `Other` row adding up the folders past `max`.
pub fn fold_rows(rows: Vec<PreviewRow>, max: usize) -> Vec<PreviewRow> {
    let (mut folders, rest): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|r| r.kind == RowKind::Folder);
    folders.sort_by(|a, b| b.on_disk.cmp(&a.on_disk).then_with(|| a.name.cmp(&b.name)));
    let past = if folders.len() > max {
        folders.split_off(max)
    } else {
        Vec::new()
    };
    let mut out = folders;
    out.extend(rest.into_iter().filter(|r| r.kind == RowKind::LooseFiles));
    if !past.is_empty() {
        out.push(past.into_iter().fold(
            PreviewRow {
                name: String::new(),
                kind: RowKind::Other,
                on_disk: 0,
                logical: 0,
                files: 0,
                done: true,
            },
            |mut o, r| {
                o.on_disk += r.on_disk;
                o.logical += r.logical;
                o.files += r.files;
                o.done &= r.done;
                o
            },
        ));
    }
    out
}
