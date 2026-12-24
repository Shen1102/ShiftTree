//! Deleting extra copies: which may go, which one stays, and a last check of every byte
//! just before each goes. The same content doesn't make a file safe to delete: a
//! project, program or game may need its own copy where it is.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rules::{Protected, Risk, Verdict};
use shifttree_core::{EntryId, EntryKind, Follow, Remap, SizeKind, Tree};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_SHARE_READ, GetFileInformationByHandle,
};

use crate::{DupGroup, sort_groups};

/// Which copy of a group stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// One that isn't in a Downloads or temporary folder, the oldest of those.
    OutsideDownloads,
    Oldest,
    Newest,
    ShortestPath,
}

/// Tells how safe it is to delete copies in one Tree.
pub struct Judge<'a> {
    tree: &'a Tree,
    protected: &'a Protected,
    /// Files with other names in the Scan.
    linked: HashSet<EntryId>,
    /// Why a folder's files may be needed where they are, once worked out.
    folders: HashMap<EntryId, Option<&'static str>>,
}

const GIT: &str = "it is part of a git project, which may need it there";
const PACKAGES: &str = "it belongs to an installed package, which needs it there";
const PROGRAM: &str = "a program or game is in this folder and may need it there";

impl<'a> Judge<'a> {
    pub fn new(tree: &'a Tree, protected: &'a Protected) -> Self {
        let linked = (0..tree.len() as u32)
            .filter_map(|i| tree.entry(i))
            .filter_map(|e| tree.hardlink_primary(e))
            .collect();
        // A project may start above the folder that was scanned.
        let root = tree.root();
        let above = tree
            .os_path(root)
            .ancestors()
            .skip(1)
            .any(|p| p.join(".git").exists());
        Judge {
            tree,
            protected,
            linked,
            folders: HashMap::from([(root, above.then_some(GIT))]),
        }
    }

    /// How safe deleting this copy is, and why not entirely.
    pub fn risk(&mut self, e: EntryId) -> (Risk, Option<String>) {
        if self.linked.contains(&e) {
            let why = "it has other names (hardlinks), so deleting one frees nothing";
            return (Risk::DontTouch, Some(why.into()));
        }
        match self.protected.verdict(&self.tree.os_path(e)) {
            Verdict::Forbidden(why) => return (Risk::DontTouch, Some(why)),
            Verdict::Caution(why) => return (Risk::Caution, Some(why)),
            Verdict::Allowed => {}
        }
        match self.tree.parent(e).and_then(|f| self.folder(f)) {
            Some(why) => (Risk::Caution, Some(why.into())),
            None => (Risk::Safe, None),
        }
    }

    fn folder(&mut self, f: EntryId) -> Option<&'static str> {
        if let Some(&known) = self.folders.get(&f) {
            // The scanned folder itself may be a project, but loose programs at the top
            // of a drive don't make the whole drive one.
            return known.or_else(|| {
                let git = f == self.tree.root() && self.tree.child_named(f, ".git").is_some();
                git.then_some(GIT)
            });
        }
        let name = self.tree.name(f).to_ascii_lowercase();
        let own = if ["node_modules", "site-packages", ".git"].contains(&name.as_str()) {
            Some(PACKAGES)
        } else if self.tree.child_named(f, ".git").is_some() {
            Some(GIT)
        } else if self.tree.children(f).any(|c| {
            self.tree.kind(c) == EntryKind::File
                && self.tree.name(c).to_ascii_lowercase().ends_with(".dll")
        }) {
            Some(PROGRAM)
        } else {
            None
        };
        let why = own.or_else(|| self.tree.parent(f).and_then(|p| self.folder(p)));
        self.folders.insert(f, why);
        why
    }
}

/// The copies `keep` would delete: all the ordinary ones but the one it keeps. Those
/// that need care or are protected are left alone, and never stand in for the one kept,
/// since whatever owns them may delete them.
pub fn extra_copies(judge: &mut Judge<'_>, group: &DupGroup, keep: Keep) -> Vec<EntryId> {
    let mut safe: Vec<EntryId> = group
        .files
        .iter()
        .copied()
        .filter(|&e| judge.risk(e).0 == Risk::Safe)
        .collect();
    let tree = judge.tree;
    safe.sort_by_cached_key(|&e| {
        let path = tree.path(e);
        let passing = path
            .split('\\')
            .any(|p| ["downloads", "temp", "tmp"].contains(&p.to_lowercase().as_str()));
        let modified = tree.modified(e);
        let oldest = modified.map_or(u64::MAX, u64::from);
        let first = match keep {
            Keep::OutsideDownloads => (u64::from(passing), oldest),
            Keep::Oldest => (oldest, u64::from(passing)),
            Keep::Newest => (
                modified.map_or(u64::MAX, |m| u64::from(u32::MAX - m)),
                u64::from(passing),
            ),
            Keep::ShortestPath => (path.chars().count() as u64, u64::from(passing)),
        };
        (first, path.chars().count(), path)
    });
    safe.into_iter().skip(1).collect()
}

/// For each copy to delete, the files of its group that stay. Fails if a group would
/// have none left, or a file isn't in any group.
pub fn plan(
    groups: &[DupGroup],
    delete: &[EntryId],
) -> Result<Vec<(EntryId, Vec<EntryId>)>, String> {
    let wanted: HashSet<EntryId> = delete.iter().copied().collect();
    let mut out = Vec::with_capacity(wanted.len());
    for g in groups {
        let (go, stay): (Vec<EntryId>, Vec<EntryId>) =
            g.files.iter().partition(|e| wanted.contains(e));
        if !go.is_empty() && stay.is_empty() {
            return Err("Every copy of a file is ticked; leave at least one".into());
        }
        out.extend(go.into_iter().map(|e| (e, stay.clone())));
    }
    if out.len() != wanted.len() {
        return Err("The duplicates changed since; find them again".into());
    }
    Ok(out)
}

/// The groups in the Tree that `Tree::without` made, less what was deleted.
pub fn remap(groups: &[DupGroup], map: &Remap) -> Vec<DupGroup> {
    let mut out: Vec<DupGroup> = groups
        .iter()
        .map(|g| DupGroup {
            files: g.files.iter().filter_map(|&e| map.get(e)).collect(),
            ..*g
        })
        .filter(|g| g.files.len() > 1)
        .collect();
    sort_groups(&mut out);
    out
}

/// The groups in a later Tree of the same place, less the files that are gone or have
/// changed since.
pub fn carry(groups: &[DupGroup], old: &Tree, new: &Tree) -> Vec<DupGroup> {
    let mut follow = Follow::new(old, new);
    let mut out: Vec<DupGroup> = groups
        .iter()
        .map(|g| DupGroup {
            files: g
                .files
                .iter()
                .filter_map(|&was| follow.find(was).map(|now| (was, now)))
                .filter(|&(was, now)| {
                    new.size(now, SizeKind::Logical) == g.size
                        && new.modified(now) == old.modified(was)
                        && !new.is_cloud_placeholder(now)
                        && new.hardlink_primary(now).is_none()
                })
                .map(|(_, now)| now)
                .collect(),
            ..*g
        })
        .filter(|g| g.files.len() > 1)
        .collect();
    sort_groups(&mut out);
    out
}

/// Compares every byte of `copy` with the files that stay, until one matches. That one
/// is returned open: nothing can change or delete it until it is dropped, so hold it
/// while the copy goes.
pub fn verify_copy(copy: &Path, kept: &[PathBuf], cancel: &AtomicBool) -> Result<File, String> {
    let (mut mine, info) = open(copy).map_err(|e| format!("it couldn't be checked: {e}"))?;
    if info.nNumberOfLinks > 1 {
        return Err("it has other names (hardlinks), so deleting this one frees nothing".into());
    }
    let mut why = "no other copy of it is still there";
    for path in kept {
        let Ok((mut other, theirs)) = open(path) else {
            continue;
        };
        if identity(&info) == identity(&theirs) {
            continue;
        }
        match same_content(&mut mine, &mut other, cancel) {
            Ok(true) => return Ok(other),
            Ok(false) => why = "the copy that would stay no longer has the same content",
            Err(_) if cancel.load(Ordering::Relaxed) => {
                return Err("cancelled before it was moved".into());
            }
            Err(_) => why = "the copy that would stay couldn't be read",
        }
    }
    Err(why.into())
}

/// Opens an ordinary file for reading, letting nobody write or delete it meanwhile.
/// Never one whose content is online: reading that would download it.
fn open(path: &Path) -> std::io::Result<(File, BY_HANDLE_FILE_INFORMATION)> {
    use std::os::windows::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path)?;
    let online = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    if !meta.is_file() || meta.file_attributes() & online != 0 {
        return Err(std::io::Error::other(
            "it is not an ordinary file on this drive",
        ));
    }
    let f = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open for as long as `f`; `info` is valid for writing.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((f, info))
}

/// Which file it is, whatever path led to it.
fn identity(i: &BY_HANDLE_FILE_INFORMATION) -> (u32, u32, u32) {
    (i.dwVolumeSerialNumber, i.nFileIndexHigh, i.nFileIndexLow)
}

fn same_content(a: &mut File, b: &mut File, cancel: &AtomicBool) -> std::io::Result<bool> {
    use std::io::Seek;
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    a.rewind()?;
    const CHUNK: u64 = 1 << 20;
    let (mut x, mut y) = (Vec::new(), Vec::new());
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("cancelled"));
        }
        x.clear();
        y.clear();
        a.take(CHUNK).read_to_end(&mut x)?;
        b.take(CHUNK).read_to_end(&mut y)?;
        if x != y {
            return Ok(false);
        }
        if x.is_empty() {
            return Ok(true);
        }
    }
}
