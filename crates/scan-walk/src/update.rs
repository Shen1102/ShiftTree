//! Instant Rescan: brings a Walk Scan up to date by reading only the folders that
//! NTFS's change journal says have changed. See docs/adr/0010.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use rayon::prelude::*;
use shifttree_core::{EntryId, EntryKind, SizeKind, Tree, TreeBuilder};

use crate::collect::{Changed, folders_of_names};
use crate::journal::{FileId, Mark, Open, Volume, identify};
use crate::{FileSystem, Listed, State, WalkError, WalkOptions, WalkResult, list, lock};

/// Where a Volume's change journal stood when a Scan began.
#[derive(Debug, Clone)]
pub struct Position {
    pub(crate) mark: Mark,
    /// The scanned folder itself, in case another one takes its place.
    pub(crate) root: FileId,
    pub(crate) open: Open,
}

impl Position {
    /// Take it before the Scan starts, so changes made during the Scan count too.
    /// None where there is no change journal to go by.
    pub fn now(root: &Path) -> Option<Self> {
        Self::earlier(root, 0)
    }

    /// Where the journal stood `seconds` ago (or as far back as it goes). For a Fast
    /// Scan: it reads the disk itself, where the latest changes may not have arrived yet.
    pub fn earlier(root: &Path, seconds: u64) -> Option<Self> {
        if crate::file_system(root) != FileSystem::Ntfs {
            return None;
        }
        let volume = Volume::open(root).ok()?;
        let (mut mark, oldest) = volume.mark().ok()?;
        if seconds > 0 {
            let unix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs();
            let time = (unix.saturating_sub(seconds) + crate::FILETIME_TO_UNIX) * 10_000_000;
            mark = volume.mark_at(time, oldest, mark).ok()?;
        }
        Some(Self {
            mark,
            root: identify(root).ok()?.0,
            open: volume.open_at(oldest, mark).ok()?,
        })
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

/// What [`refresh`] found.
#[derive(Debug)]
pub enum Refreshed {
    /// The Tree still stands; go on from here next time.
    Same(Position),
    Changed(Box<Updated>),
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("the scan was cancelled")]
    Cancelled,
    /// Only a full Scan will do.
    #[error("{0}")]
    NeedsFullScan(String),
}

pub(crate) fn full(why: impl ToString) -> UpdateError {
    UpdateError::NeedsFullScan(why.to_string())
}

/// The journal's position now, and the real path of `root`, if the journal still holds
/// everything since `since` and `root` is still the same folder.
pub(crate) fn unbroken(
    volume: &Volume,
    root: &Path,
    since: &Position,
) -> Result<(Mark, PathBuf), UpdateError> {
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
    Ok((now, root_path))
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
    always(update_unless(old, root, since, opts, false)?)
}

/// Like [`update`], but makes no new Tree if it would be the same as `old` (a folder's
/// "last changed" aside). Files that some program keeps open count as changed each time,
/// so on a drive in use there is nearly always something to look at.
pub fn refresh(
    old: &Tree,
    root: &Path,
    since: &Position,
    opts: &WalkOptions,
) -> Result<Refreshed, UpdateError> {
    update_unless(old, root, since, opts, true)
}

fn always(r: Refreshed) -> Result<Updated, UpdateError> {
    match r {
        Refreshed::Changed(u) => Ok(*u),
        Refreshed::Same(_) => Err(full("no new results")),
    }
}

fn update_unless(
    old: &Tree,
    root: &Path,
    since: &Position,
    opts: &WalkOptions,
    same: bool,
) -> Result<Refreshed, UpdateError> {
    let volume = Volume::open(root).map_err(full)?;
    let (now, root_path) = unbroken(&volume, root, since)?;
    let mut open = since.open.clone();
    let mut changes = volume.changes(since.mark, now, &mut open).map_err(full)?;
    // Writing to a Hardlink through one name leaves no word of its other names.
    changes.relinked.extend(
        old.hardlink_identities()
            .map(|id| (id, 0))
            .filter(|id| changes.files.contains(id)),
    );
    let pool = crate::pool(root, opts).map_err(full)?;
    pool.install(|| {
        let paths = changed_folders(&volume, &changes.parents, &changes.relinked, &root_path)?;
        let (folders, _) = locate(old, root, &paths);
        // Reading most of the folders one by one gains nothing.
        if folders.len() > 1000 && folders.len() > old.len() / 20 {
            return Err(full("too much has changed"));
        }
        let listings: Vec<_> = folders
            .into_par_iter()
            .map(|(id, path, _)| {
                let listing = (!opts.cancel.load(Ordering::Relaxed)).then(|| list(&path));
                (id, path, listing)
            })
            .collect();
        if opts.cancel.load(Ordering::Relaxed) {
            return Err(UpdateError::Cancelled);
        }
        let position = Position {
            mark: now,
            root: since.root,
            open,
        };
        if same && unchanged(old, root, &listings, &changes.fresh, opts) {
            return Ok(Refreshed::Same(position));
        }
        let r = merge(old, root, listings, &changes.fresh, None, opts)?;
        Ok(Refreshed::Changed(Box::new(Updated {
            tree: r.0.tree,
            skipped: r.0.skipped,
            folders: r.1,
            position,
        })))
    })
}

/// `old`, a Fast Scan of `root`, brought up to date with what the admin Scanner
/// collected. Sizes of files that did not change are kept: the Fast Scan read them from
/// the files' own records, which is more exact than a folder listing.
pub fn apply(
    old: &Tree,
    root: &Path,
    changed: Changed,
    opts: &WalkOptions,
) -> Result<Updated, UpdateError> {
    always(apply_unless(old, root, changed, opts, false)?)
}

/// [`refresh`] for a Fast Scan, as [`apply`] is [`update`] for one.
pub fn refresh_from(
    old: &Tree,
    root: &Path,
    changed: Changed,
    opts: &WalkOptions,
) -> Result<Refreshed, UpdateError> {
    apply_unless(old, root, changed, opts, true)
}

fn apply_unless(
    old: &Tree,
    root: &Path,
    changed: Changed,
    opts: &WalkOptions,
    same: bool,
) -> Result<Refreshed, UpdateError> {
    let paths: HashSet<PathBuf> = changed.folders.keys().cloned().collect();
    let (found, astray) = locate(old, root, &paths);
    // A changed folder the Tree does not have must be inside one that was read again (it
    // is new, or just went).
    let read: HashSet<EntryId> = found.iter().filter(|f| f.2).map(|f| f.0).collect();
    let lost = astray.iter().find(|(near, _)| !read.contains(near));
    if let Some((near, path)) = lost {
        return Err(full(format!(
            "the last scan did not have {} (only {}), which changed",
            path.display(),
            old.path(*near)
        )));
    }
    let mut given: HashMap<PathBuf, Vec<Listed>> = changed
        .folders
        .into_iter()
        .map(|(p, items)| (root.join(p), items))
        .collect();
    for (id, path, _) in found.iter().filter(|f| f.2) {
        let Some(items) = given.get_mut(path) else {
            continue;
        };
        let before: HashMap<OsString, EntryId> = old
            .children(*id)
            .filter(|&c| old.kind(c) == EntryKind::File)
            .map(|c| (old.os_name(c), c))
            .collect();
        for item in items.iter_mut().filter(|i| !i.is_dir) {
            if item.file_id.is_none_or(|id| changed.touched.contains(&id)) {
                continue;
            }
            if let Some(&was) = before.get(&item.name) {
                let sized = old.hardlink_primary(was).unwrap_or(was);
                item.logical = old.size(sized, SizeKind::Logical);
                item.on_disk = old.size(sized, SizeKind::OnDisk);
                item.modified = old.modified(was).unwrap_or(0);
                item.attributes &= !crate::CLOUD_ATTRIBUTES;
                if old.is_cloud_placeholder(was) {
                    item.attributes |= crate::FILE_ATTRIBUTE_OFFLINE;
                }
                item.settled = true;
            }
        }
    }
    let pool = crate::pool(root, opts).map_err(full)?;
    let listings: Vec<Listing> = found
        .into_iter()
        .filter(|f| f.2)
        .filter_map(|(id, path, _)| {
            // A copy: if this folder turns out to be another one, it is walked instead.
            let items = given.get(&path)?.clone();
            Some((id, path, Some(Ok(items))))
        })
        .collect();
    if same && unchanged(old, root, &listings, &changed.fresh, opts) {
        return Ok(Refreshed::Same(changed.until));
    }
    let (r, folders) =
        pool.install(|| merge(old, root, listings, &changed.fresh, Some(given), opts))?;
    Ok(Refreshed::Changed(Box::new(Updated {
        tree: r.tree,
        skipped: r.skipped,
        folders,
        position: changed.until,
    })))
}

/// Whether the listings say what `old` says already. When unsure, no.
fn unchanged(
    old: &Tree,
    root: &Path,
    listings: &[Listing],
    fresh: &HashSet<FileId>,
    opts: &WalkOptions,
) -> bool {
    let state = State::new(root, opts, TreeBuilder::new("", 0), 1);
    let identity = |i: &Listed| {
        (!i.is_dir)
            .then(|| crate::hardlink_identity(state.fs, i.file_id))
            .flatten()
    };
    // Whoever has another name in the Tree, or gets one now: all its folders are listed.
    let mut linked: HashSet<u64> = old.hardlink_identities().collect();
    let mut seen = HashSet::new();
    for item in listings.iter().filter_map(|l| l.2.as_ref()?.as_ref().ok()) {
        for id in item.iter().filter_map(identity) {
            if !seen.insert(id) {
                linked.insert(id);
            }
        }
    }
    listings.iter().all(|(folder, _, listing)| {
        let items = match listing {
            Some(Ok(items)) if !old.is_unreadable(*folder) => items,
            Some(Err(_)) => return old.is_unreadable(*folder),
            _ => return false,
        };
        let mut before: HashMap<OsString, EntryId> = old
            .children(*folder)
            .filter(|&c| *folder != old.root() || old.name(c) != shifttree_core::UNKNOWN)
            .map(|c| (old.os_name(c), c))
            .collect();
        items.iter().all(|item| {
            let Some(was) = before.remove(&item.name) else {
                return false;
            };
            if item.is_dir || old.kind(was) == EntryKind::Folder {
                return item.is_dir
                    && old.kind(was) == EntryKind::Folder
                    && item.file_id.is_some_and(|id| !fresh.contains(&id));
            }
            let cloud = crate::classify(false, item.attributes, item.reparse_tag).1;
            let sized = old.hardlink_primary(was).unwrap_or(was);
            old.is_cloud_placeholder(was) == cloud
                && old.size(sized, SizeKind::Logical) == item.logical
                && (cloud || old.size(sized, SizeKind::OnDisk) == state.on_disk(item))
                && old.modified(was).unwrap_or(0) == item.modified
                && old.hardlink_identity(was) == identity(item).filter(|id| linked.contains(id))
        }) && before.is_empty()
    })
}

/// `path` relative to `root`, if it is inside it and could be in a Tree.
fn inside(root: &Path, path: &Path) -> Option<PathBuf> {
    let path = path.strip_prefix(root).ok()?;
    // NTFS keeps its own files there, and those deleted while still open. Nobody may list
    // it, not even an admin, and no Scan has it.
    let ntfs = root.parent().is_none() && path.starts_with("$Extend");
    (!ntfs).then(|| path.to_path_buf())
}

/// The changed folders inside `root`, relative to it.
pub(crate) fn changed_folders(
    volume: &Volume,
    parents: &HashSet<FileId>,
    relinked: &HashSet<FileId>,
    root: &Path,
) -> Result<HashSet<PathBuf>, UpdateError> {
    let inside = |p: &Path| inside(root, p);
    let mut found: HashSet<PathBuf> = parents
        .par_iter()
        .filter_map(|&id| match volume.path_of(id) {
            Ok(p) => p.as_deref().and_then(inside).map(Ok),
            Err(e) => Some(Err(full(e))),
        })
        .collect::<Result<_, _>>()?;
    // The size of a file with several names may move between them, so read the folders
    // of all of them.
    found.extend(folders_of_names(volume, relinked, inside)?);
    Ok(found)
}

/// The Entries of these folders in `old`, parents before children. For a folder that
/// `old` does not have, its nearest known parent: listing that one will find it. The flag
/// says whether the folder itself was among `paths`; the second list has the paths that
/// `old` does not have, with that parent.
#[allow(clippy::type_complexity)]
fn locate<'p>(
    old: &Tree,
    root: &Path,
    paths: &'p HashSet<PathBuf>,
) -> (Vec<(EntryId, PathBuf, bool)>, Vec<(EntryId, &'p Path)>) {
    let mut astray = Vec::new();
    let mut subfolders: HashMap<EntryId, HashMap<OsString, EntryId>> = HashMap::new();
    let mut found: HashMap<EntryId, (usize, PathBuf, bool)> = HashMap::new();
    for path in paths {
        // Not `Tree::os_path`: a drive is `D:` there, which means its current folder.
        let (mut at, mut depth, mut full, mut exact) = (old.root(), 0, root.to_path_buf(), true);
        for part in path.components() {
            let names = subfolders.entry(at).or_insert_with(|| {
                old.children(at)
                    .filter(|&c| old.kind(c) == EntryKind::Folder)
                    .map(|c| (old.os_name(c), c))
                    .collect()
            });
            let Some(&next) = names.get(part.as_os_str()) else {
                exact = false;
                astray.push((at, path.as_path()));
                break;
            };
            at = next;
            depth += 1;
            full.push(part);
        }
        found.entry(at).or_insert((depth, full, false)).2 |= exact;
    }
    let mut found: Vec<_> = found.into_iter().collect();
    found.sort_unstable_by_key(|&(id, (depth, ..))| (depth, id));
    let found = found
        .into_iter()
        .map(|(id, (_, path, exact))| (id, path, exact))
        .collect();
    (found, astray)
}

type Listing = (EntryId, PathBuf, Option<std::io::Result<Vec<Listed>>>);

fn merge(
    old: &Tree,
    root: &Path,
    listings: Vec<Listing>,
    fresh: &HashSet<FileId>,
    given: Option<HashMap<PathBuf, Vec<Listed>>>,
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

    let mut state = State::new(
        root,
        opts,
        TreeBuilder::from_tree(old, &left_out, &relisted),
        n as u64,
    );
    state.given = given.map(std::sync::Mutex::new);
    let state = state;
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
    if state.not_given.load(Ordering::Relaxed) {
        return Err(full("a new folder's contents are missing"));
    }
    match state.finish() {
        Ok(r) => Ok((r, folders)),
        Err(WalkError::Cancelled) => Err(UpdateError::Cancelled),
        Err(e) => Err(full(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::inside;
    use std::path::{Path, PathBuf};

    #[test]
    fn folders_only_ntfs_itself_uses_are_left_out() {
        let of = |root, path| inside(Path::new(root), Path::new(path));
        let some = |p| Some(PathBuf::from(p));
        assert_eq!(of(r"\\?\D:\", r"\\?\D:\a\b"), some(r"a\b"));
        assert_eq!(of(r"\\?\D:\", r"\\?\D:\"), some(""));
        assert_eq!(of(r"\\?\D:\a", r"\\?\D:\ab"), None);
        // Files deleted while open wait in there, closed even to admins.
        assert_eq!(of(r"\\?\D:\", r"\\?\D:\$Extend\$Deleted"), None);
        assert_eq!(of(r"\\?\D:\", r"\\?\D:\$Extend"), None);
        // Elsewhere it is a name like any other.
        assert_eq!(of(r"\\?\D:\a", r"\\?\D:\a\$Extend\x"), some(r"$Extend\x"));
        assert_eq!(of(r"\\?\D:\", r"\\?\D:\a\$Extend"), some(r"a\$Extend"));
    }
}
