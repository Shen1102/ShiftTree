//! Comparison: what changed between two Snapshots of the same Volume.

use std::collections::HashMap;

use crate::tree::{EntryId, SizeKind, Tree};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeStatus {
    Grew,
    Shrank,
    /// Only in the newer Tree. Its contents are not listed separately.
    Added,
    /// Only in the older Tree. Its contents are not listed separately.
    Removed,
}

/// One Entry whose Size on Disk differs between the two Trees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub status: ChangeStatus,
    pub old: u64,
    pub new: u64,
}

impl Change {
    pub fn delta(&self) -> i128 {
        i128::from(self.new) - i128::from(self.old)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Comparison {
    changes: Vec<Change>,
    /// Per change: a folder that grew or shrank, so only adds up changes below it.
    sums: Vec<bool>,
}

impl Comparison {
    /// Biggest change in Size on Disk first; ties by path.
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// The changes worth listing, biggest first: files that grew or shrank, and
    /// whatever was added or removed whole. Folders that only add up the changes
    /// inside them are left out.
    pub fn notable(&self) -> impl Iterator<Item = &Change> {
        self.changes
            .iter()
            .zip(&self.sums)
            .filter(|(_, sum)| !**sum)
            .map(|(c, _)| c)
    }

    /// The change at `path`, matched case-insensitively.
    pub fn get(&self, path: &str) -> Option<&Change> {
        self.changes
            .iter()
            .find(|c| c.path.eq_ignore_ascii_case(path))
    }
}

/// Matches Entries by path (case-insensitive, as Windows does). A moved or renamed
/// Entry therefore shows as Removed at its old path and Added at its new one.
pub fn compare(old: &Tree, new: &Tree) -> Comparison {
    let mut changes: Vec<(Change, bool)> = Vec::new();
    let mut stack = vec![(old.root(), new.root())];
    while let Some((o, n)) = stack.pop() {
        let (os, ns) = (old.size(o, SizeKind::OnDisk), new.size(n, SizeKind::OnDisk));
        // Equal totals don't mean nothing changed below (a file may have moved
        // between subfolders), so always descend.
        if os != ns {
            let status = if ns > os {
                ChangeStatus::Grew
            } else {
                ChangeStatus::Shrank
            };
            let folder = new.kind(n) == crate::tree::EntryKind::Folder;
            changes.push((
                Change {
                    path: new.path(n),
                    status,
                    old: os,
                    new: ns,
                },
                folder,
            ));
        }

        let mut old_kids: HashMap<String, EntryId> = old
            .children(o)
            .map(|c| (old.name(c).to_lowercase(), c))
            .collect();
        for nc in new.children(n) {
            match old_kids.remove(&new.name(nc).to_lowercase()) {
                Some(oc) => stack.push((oc, nc)),
                None => push_one_sided(&mut changes, new, nc, ChangeStatus::Added),
            }
        }
        for oc in old_kids.into_values() {
            push_one_sided(&mut changes, old, oc, ChangeStatus::Removed);
        }
    }
    changes.sort_by(|(a, _), (b, _)| {
        b.delta()
            .abs()
            .cmp(&a.delta().abs())
            .then_with(|| a.path.cmp(&b.path))
    });
    let (changes, sums) = changes.into_iter().unzip();
    Comparison { changes, sums }
}

fn push_one_sided(
    changes: &mut Vec<(Change, bool)>,
    tree: &Tree,
    id: EntryId,
    status: ChangeStatus,
) {
    let size = tree.size(id, SizeKind::OnDisk);
    if size == 0 {
        return;
    }
    let (old, new) = if status == ChangeStatus::Added {
        (0, size)
    } else {
        (size, 0)
    };
    changes.push((
        Change {
            path: tree.path(id),
            status,
            old,
            new,
        },
        false,
    ));
}
