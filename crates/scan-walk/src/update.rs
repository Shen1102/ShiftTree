//! Instant Rescan: brings a Walk Scan up to date by reading only the folders that
//! NTFS's change journal says have changed. See docs/adr/0010.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use rayon::prelude::*;
use shifttree_core::{EntryId, EntryKind, Tree, TreeBuilder};

use crate::journal::{FileId, Mark, Volume, identify, names_of};
use crate::{FileSystem, Listed, State, WalkError, WalkOptions, WalkResult, list, lock};

/// Where a Volume's change journal stood when a Scan began.
#[derive(Debug, Clone)]
pub struct Position {
    mark: Mark,
    /// The scanned folder itself, in case another one takes its place.
    root: FileId,
}

impl Position {
    /// Take it before the Scan starts, so changes made during the Scan count too.
    /// None where there is no change journal to go by.
    pub fn now(root: &Path) -> Option<Self> {
        if crate::file_system(root) != FileSystem::Ntfs {
            return None;
        }
        let (mark, _) = Volume::open(root).ok()?.mark().ok()?;
        let (root, _) = identify(root).ok()?;
        Some(Self { mark, root })
    }
}

#[derive(Debug)]
pub struct Updated {
    pub tree: Tree,
    /// Folders that could not be read this time. Older ones are still marked
    /// Unreadable in the Tree.
    pub skipped: Vec<crate::Skipped>,
    /// Folders that were read again.
    pub folders: usize,
    /// For the next update.
    pub position: Position,
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("the scan was cancelled")]
    Cancelled,
    /// Only a full Scan will do.
    #[error("{0}")]
    NeedsFullScan(String),
}

fn full(why: impl ToString) -> UpdateError {
    UpdateError::NeedsFullScan(why.to_string())
}

/// `old`, a Walk Scan of `root` that began at `since`, brought up to date. The result
/// is what a new Walk Scan would find, except that a folder's "last changed" may stay
/// at that of something since deleted from it.
pub fn update(
    old: &Tree,
    root: &Path,
    since: &Position,
    opts: &WalkOptions,
) -> Result<Updated, UpdateError> {
    let volume = Volume::open(root).map_err(full)?;
    let (now, oldest) = volume.mark().map_err(full)?;
    if now.journal != since.mark.journal || since.mark.next < oldest {
        return Err(full(
            "the change journal no longer reaches back to the last scan",
        ));
    }
    let (root_id, root_path) = identify(root).map_err(full)?;
    if root_id != since.root {
        return Err(full("the folder was replaced by another"));
    }
    let mut changes = volume.changes(since.mark, now).map_err(full)?;
    // Writing to a Hardlink through one name leaves no word of its other names.
    changes.relinked.extend(
        old.hardlink_identities()
            .map(|id| (id, 0))
            .filter(|id| changes.files.contains(id)),
    );
    let pool = crate::pool(root, opts).map_err(full)?;
    pool.install(|| {
        let paths = changed_folders(&volume, &changes.parents, &changes.relinked, &root_path)?;
        let folders = locate(old, root, &paths);
        // Reading most of the folders one by one gains nothing.
        if folders.len() > 1000 && folders.len() > old.len() / 20 {
            return Err(full("too much has changed"));
        }
        let listings: Vec<_> = folders
            .into_par_iter()
            .map(|(id, path)| {
                let listing = (!opts.cancel.load(Ordering::Relaxed)).then(|| list(&path));
                (id, path, listing)
            })
            .collect();
        if opts.cancel.load(Ordering::Relaxed) {
            return Err(UpdateError::Cancelled);
        }
        let r = merge(old, root, listings, &changes.fresh, opts)?;
        Ok(Updated {
            tree: r.0.tree,
            skipped: r.0.skipped,
            folders: r.1,
            position: Position {
                mark: now,
                root: root_id,
            },
        })
    })
}

/// The changed folders inside `root`, relative to it.
fn changed_folders(
    volume: &Volume,
    parents: &HashSet<FileId>,
    relinked: &HashSet<FileId>,
    root: &Path,
) -> Result<HashSet<PathBuf>, UpdateError> {
    let inside = |p: &Path| p.strip_prefix(root).ok().map(Path::to_path_buf);
    let mut found: HashSet<PathBuf> = parents
        .par_iter()
        .filter_map(|&id| match volume.path_of(id) {
            Ok(p) => p.as_deref().and_then(inside).map(Ok),
            Err(e) => Some(Err(full(e))),
        })
        .collect::<Result<_, _>>()?;
    // The size of a file with several names may move between them, so read the folders
    // of all of them.
    let linked: Vec<Vec<PathBuf>> = relinked
        .par_iter()
        .map(|&id| {
            let Some(path) = volume.path_of(id).map_err(full)? else {
                return Ok(Vec::new());
            };
            let names = names_of(&path).map_err(full)?;
            Ok(names
                .iter()
                .filter_map(|n| n.parent().and_then(inside))
                .collect())
        })
        .collect::<Result<_, UpdateError>>()?;
    found.extend(linked.into_iter().flatten());
    Ok(found)
}

/// The Entries of these folders in `old`, parents before children. For a folder that
/// `old` does not have, its nearest known parent: listing that one will find it.
fn locate(old: &Tree, root: &Path, paths: &HashSet<PathBuf>) -> Vec<(EntryId, PathBuf)> {
    let mut subfolders: HashMap<EntryId, HashMap<OsString, EntryId>> = HashMap::new();
    let mut found: HashMap<EntryId, (usize, PathBuf)> = HashMap::new();
    for path in paths {
        // Not `Tree::os_path`: a drive is `D:` there, which means its current folder.
        let (mut at, mut depth, mut full) = (old.root(), 0, root.to_path_buf());
        for part in path.components() {
            let names = subfolders.entry(at).or_insert_with(|| {
                old.children(at)
                    .filter(|&c| old.kind(c) == EntryKind::Folder)
                    .map(|c| (old.os_name(c), c))
                    .collect()
            });
            let Some(&next) = names.get(part.as_os_str()) else {
                break;
            };
            at = next;
            depth += 1;
            full.push(part);
        }
        found.insert(at, (depth, full));
    }
    let mut found: Vec<_> = found.into_iter().collect();
    found.sort_unstable_by_key(|&(id, (depth, _))| (depth, id));
    found
        .into_iter()
        .map(|(id, (_, path))| (id, path))
        .collect()
}

type Listing = (EntryId, PathBuf, Option<std::io::Result<Vec<Listed>>>);

fn merge(
    old: &Tree,
    root: &Path,
    listings: Vec<Listing>,
    fresh: &HashSet<FileId>,
    opts: &WalkOptions,
) -> Result<(WalkResult, usize), UpdateError> {
    let n = old.len();
    let mut left_out = vec![false; n];
    let mut gone = vec![false; n];
    let mut relisted = vec![false; n];
    let mut todo = Vec::new();
    // Parents come first, so whatever a listing shows to be gone is not looked at again.
    for (folder, path, listing) in listings {
        if gone[folder.index() as usize] {
            continue;
        }
        let Some(listing) = listing else {
            return Err(UpdateError::Cancelled);
        };
        relisted[folder.index() as usize] = true;
        let mut known = HashMap::new();
        if let Ok(items) = &listing {
            let mut before: HashMap<OsString, EntryId> = old
                .children(folder)
                .filter(|&c| old.kind(c) == EntryKind::Folder)
                .map(|c| (old.os_name(c), c))
                .collect();
            for item in items.iter().filter(|i| i.is_dir) {
                let same = item.file_id.is_some_and(|id| !fresh.contains(&id));
                if same && let Some(id) = before.remove(&item.name) {
                    known.insert(item.name.clone(), u64::from(id.index()));
                }
            }
        }
        let mut stack = Vec::new();
        for c in old.children(folder) {
            left_out[c.index() as usize] = true;
            let kept = old.kind(c) == EntryKind::Folder
                && known.get(&old.os_name(c)) == Some(&u64::from(c.index()));
            if !kept {
                stack.push(c);
            }
        }
        while let Some(id) = stack.pop() {
            left_out[id.index() as usize] = true;
            gone[id.index() as usize] = true;
            stack.extend(old.children(id));
        }
        todo.push((folder, path, listing, known));
    }

    let state = State::new(
        root,
        opts,
        TreeBuilder::from_tree(old, &left_out, &relisted),
        n as u64,
    );
    let folders = todo.len();
    rayon::scope(|s| {
        for (folder, path, listing, known) in todo {
            let key = u64::from(folder.index());
            match listing {
                Ok(items) => state.add_listing(s, path, key, items, Some(crate::LOOSE), &known),
                Err(reason) => {
                    lock(&state.builder).mark_unreadable(key);
                    lock(&state.skipped).push(crate::Skipped { path, reason });
                }
            }
        }
    });
    match state.finish() {
        Ok(r) => Ok((r, folders)),
        Err(WalkError::Cancelled) => Err(UpdateError::Cancelled),
        Err(e) => Err(full(e)),
    }
}
