//! Space in a folder by how long ago its files were last changed.

use shifttree_core::{EntryId, EntryKind, SizeKind, Tree};

use crate::breakdown::{Filter, each_under};

const DAY: u64 = 86_400;

/// Bands are newest first: a file is in the first one it is not too old for. Changed at
/// most a month, six months, a year, two years or five years ago; then older; then
/// files whose date is not known.
const MAX_DAYS: [u64; 5] = [30, 182, 365, 730, 1826];

/// How many bands there are.
pub const AGE_BANDS: usize = MAX_DAYS.len() + 2;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AgeBand {
    pub size: u64,
    pub files: u64,
}

/// Space by age under one folder. Everything here adds up to the folder's size.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ages {
    pub bands: [AgeBand; AGE_BANDS],
    /// Space folders take themselves, which has no age.
    pub folders: u64,
}

/// The oldest time still in each band but the last two. Counted from the start of the
/// day (UTC), so that a band and its filter agree when asked for a little later.
fn starts(now: u64) -> [u32; MAX_DAYS.len()] {
    let today = now / DAY * DAY;
    MAX_DAYS.map(|d| u32::try_from(today.saturating_sub(d * DAY).max(1)).unwrap_or(u32::MAX))
}

impl Filter {
    /// The files of band `band` of [`ages`] at `now` (Unix seconds).
    pub fn age(band: usize, now: u64) -> Option<Self> {
        let starts = starts(now);
        let (from, to) = match band {
            _ if band == AGE_BANDS - 1 => (0, 0),
            0 => (starts[0], u32::MAX),
            _ => (
                starts.get(band).copied().unwrap_or(1),
                starts.get(band - 1)?.saturating_sub(1),
            ),
        };
        Some(Self::Changed { from, to })
    }
}

/// Adds up the files under `root` by how long before `now` they were last changed.
pub fn ages(tree: &Tree, root: EntryId, by: SizeKind, now: u64) -> Ages {
    let starts = starts(now);
    let mut out = Ages::default();
    each_under(tree, root, |id| {
        let size = tree.size(id, by);
        if tree.kind(id) == EntryKind::File {
            let band = match tree.modified(id) {
                None => AGE_BANDS - 1,
                Some(m) => starts.iter().position(|&s| m >= s).unwrap_or(starts.len()),
            };
            out.bands[band].size += size;
            out.bands[band].files += tree.file_count(id);
        } else {
            let inside: u64 = tree.children(id).map(|c| tree.size(c, by)).sum();
            out.folders += size.saturating_sub(inside);
        }
    });
    out
}
