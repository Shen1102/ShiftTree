//! Walk Scan: enumerates folders through the normal file APIs, in parallel.
//! Works without admin rights and on any file system. See docs/adr/0004.
//!
//! On Windows each folder is listed with one batched call
//! (`GetFileInformationByHandleEx(FileIdExtdDirectoryInfo)`) that returns names,
//! sizes, attributes and file IDs together, so no file is opened individually.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use shifttree_core::{EntryKind, RawEntry, Tree, TreeBuilder, TreeError};

#[cfg(windows)]
pub mod collect;
#[cfg(windows)]
mod journal;
mod preview;
#[cfg(windows)]
pub mod update;
#[cfg(windows)]
mod win;

use preview::{Bucket, LOOSE};
pub use preview::{LivePreview, PreviewRow, RowKind, fold_rows};

#[derive(Debug, Clone, Default)]
pub struct WalkOptions {
    /// Worker threads; 0 means one per CPU core, 1 lists folders one at a time (kinder to HDDs).
    pub threads: usize,
    /// Set to true from any thread to stop the Scan.
    pub cancel: Arc<AtomicBool>,
    /// Number of Entries found so far; readable from any thread while the Scan runs.
    pub progress: Arc<AtomicU64>,
    /// Running totals per top-level folder, readable while the Scan runs.
    pub preview: Option<Arc<LivePreview>>,
}

#[derive(Debug)]
pub struct WalkResult {
    pub tree: Tree,
    /// Folders that could not be read; the Scan carried on without them.
    pub skipped: Vec<Skipped>,
}

#[derive(Debug)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: std::io::Error,
}

#[derive(Debug, thiserror::Error)]
pub enum WalkError {
    #[error("the scan was cancelled")]
    Cancelled,
    #[error("cannot read {path}: {source}")]
    Root {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Tree(#[from] TreeError),
    #[error("could not start scan threads: {0}")]
    Threads(String),
}

/// One item from a folder listing.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    /// Exactly as the file system has it; may not be valid Unicode.
    pub name: std::ffi::OsString,
    pub is_dir: bool,
    pub logical: u64,
    pub on_disk: u64,
    pub attributes: u32,
    pub reparse_tag: u32,
    /// The file system's 128-bit file ID as (low, high) halves, if it reported one.
    pub file_id: Option<(u64, u64)>,
    /// Last written, in Unix seconds; 0 when not known.
    pub modified: u32,
    /// The sizes are known to be right as they are (carried over from an earlier Scan).
    pub settled: bool,
}

const ROOT_KEY: u64 = 0;

/// Seconds from 1601 (FILETIME's start) to 1970.
const FILETIME_TO_UNIX: u64 = 11_644_473_600;

pub(crate) fn unix_seconds(filetime: u64) -> Option<u32> {
    (filetime / 10_000_000)
        .checked_sub(FILETIME_TO_UNIX)
        .filter(|&s| s > 0)
        .and_then(|s| u32::try_from(s).ok())
}

/// File-system helpers the Fast Scan shares with the Walk Scan, so both modes
/// measure the same way.
#[cfg(windows)]
pub mod sys {
    use std::ffi::OsString;
    use std::path::Path;

    /// Whether the drive holding `path` is a spinning disk (None when Windows can't say).
    pub fn seek_penalty(path: &Path) -> Option<bool> {
        crate::drive(path).seek_penalty
    }

    /// The space a file really uses (compressed, sparse and WOF files included).
    pub fn compressed_size(path: &Path) -> Option<u64> {
        crate::win::compressed_size(path)
    }

    /// The space in use on the drive whose root is `root`, to tell what a Scan of it
    /// missed. None for a network drive: that may show only one folder of the server's
    /// disk, but Windows gives the numbers of the whole disk.
    pub fn used_space(root: &Path) -> Option<u64> {
        if crate::drive(root).remote {
            return None;
        }
        crate::win::volume_space(root).map(|(total, free)| total.saturating_sub(free))
    }

    /// Whether `path` is on a network share or a mapped network drive.
    pub fn is_remote(path: &Path) -> bool {
        crate::drive(path).remote
    }

    /// A Windows FILETIME (100 ns since 1601) as Unix seconds, if after 1970 and
    /// before 2106 (what a Tree keeps).
    pub fn unix_seconds(filetime: u64) -> Option<u32> {
        crate::unix_seconds(filetime)
    }

    /// Lets this process (which must have admin rights) read folders that are closed even
    /// to admins, as a Fast Scan does.
    pub fn read_closed_folders() -> std::io::Result<()> {
        crate::win::enable_backup_privilege()
    }

    /// The exact names in a folder (names that are not valid Unicode included).
    pub fn list_names(dir: &Path) -> std::io::Result<Vec<OsString>> {
        Ok(crate::list(dir)?.into_iter().map(|l| l.name).collect())
    }
}

pub fn walk(root: &Path, opts: &WalkOptions) -> Result<WalkResult, WalkError> {
    let first = list(root).map_err(|source| WalkError::Root {
        path: root.to_path_buf(),
        source,
    })?;

    let pool = pool(root, opts)?;
    let volume = root.to_string_lossy().trim_end_matches('\\').to_string();
    // Each folder's listing goes straight into the builder: no second copy of the Scan.
    let builder = TreeBuilder::new(volume, ROOT_KEY);
    let state = State::new(root, opts, builder, ROOT_KEY + 1);
    let none = HashMap::new();
    pool.scope(|s| state.add_listing(s, root.to_path_buf(), ROOT_KEY, first, None, &none));
    state.finish()
}

fn pool(root: &Path, opts: &WalkOptions) -> Result<rayon::ThreadPool, WalkError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(match opts.threads {
            0 => auto_threads(
                std::thread::available_parallelism().map_or(4, |n| n.get()),
                drive(root),
            ),
            n => n,
        })
        .build()
        .map_err(|e| WalkError::Threads(e.to_string()))
}

struct State<'a> {
    fs: FileSystem,
    /// Cluster size on NTFS and ReFS: an allocation that is not a whole number of clusters
    /// is data stored inside the file table, which uses no space (ADR 0007).
    resident_check: Option<u64>,
    /// On a network share: what the server says about the disk behind it may not be so.
    remote: bool,
    next_key: AtomicU64,
    builder: Mutex<TreeBuilder>,
    skipped: Mutex<Vec<Skipped>>,
    cancel: &'a AtomicBool,
    progress: &'a AtomicU64,
    preview: Option<&'a LivePreview>,
    /// Folders already listed by someone who could (the admin Scanner), by full path.
    /// If there are any, no others are read here.
    given: Option<Mutex<HashMap<PathBuf, Vec<Listed>>>>,
    /// A folder was wanted that is not in `given`.
    not_given: AtomicBool,
}

impl<'a> State<'a> {
    /// `next_key` is the first Scanner key not used in `builder` yet.
    fn new(root: &Path, opts: &'a WalkOptions, builder: TreeBuilder, next_key: u64) -> Self {
        let fs = file_system(root);
        State {
            fs,
            remote: drive(root).remote,
            resident_check: if matches!(fs, FileSystem::Ntfs | FileSystem::Refs) {
                cluster_size(root)
            } else {
                None
            },
            next_key: AtomicU64::new(next_key),
            builder: Mutex::new(builder),
            skipped: Mutex::new(Vec::new()),
            cancel: &opts.cancel,
            progress: &opts.progress,
            preview: opts.preview.as_deref(),
            given: None,
            not_given: AtomicBool::new(false),
        }
    }

    fn finish(self) -> Result<WalkResult, WalkError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(WalkError::Cancelled);
        }
        let builder = self.builder.into_inner().unwrap_or_else(|p| p.into_inner());
        Ok(WalkResult {
            tree: builder.finish()?,
            skipped: self.skipped.into_inner().unwrap_or_else(|p| p.into_inner()),
        })
    }

    /// The Size on Disk an item gets in the Tree.
    fn on_disk(&self, item: &Listed) -> u64 {
        size_on_disk(item, self.resident_check, self.remote)
    }

    /// What tells this file's names apart from other files, if anything does.
    fn hardlink(&self, item: &Listed) -> Option<u64> {
        if item.is_dir {
            return None;
        }
        let id = hardlink_identity(self.fs, item.file_id)?;
        Some(if self.remote {
            remote_identity(id, item)
        } else {
            id
        })
    }

    fn visit<'s>(&'s self, s: &rayon::Scope<'s>, dir: PathBuf, key: u64, bucket: Bucket) {
        if !self.cancel.load(Ordering::Relaxed) {
            let listing = match &self.given {
                None => list(&dir),
                Some(given) => lock(given).remove(&dir).ok_or_else(|| {
                    self.not_given.store(true, Ordering::Relaxed);
                    std::io::ErrorKind::NotFound.into()
                }),
            };
            match listing {
                Ok(items) => self.add_listing(s, dir, key, items, Some(bucket), &HashMap::new()),
                Err(reason) => {
                    lock(&self.builder).mark_unreadable(key);
                    lock(&self.skipped).push(Skipped { path: dir, reason });
                }
            }
        }
        if let Some(p) = self.preview {
            p.close(bucket);
        }
    }

    fn add_listing<'s>(
        &'s self,
        s: &rayon::Scope<'s>,
        dir: PathBuf,
        parent: u64,
        items: Vec<Listed>,
        // None for the scanned root itself, whose folders each start a bucket.
        bucket: Option<Bucket>,
        // Folders whose contents the builder already has, and under which key.
        known: &HashMap<OsString, u64>,
    ) {
        if bucket.is_none()
            && let Some(p) = self.preview
        {
            let folders = items.iter().filter(|i| i.is_dir);
            p.start(
                folders
                    .map(|i| i.name.to_string_lossy().into_owned())
                    .collect(),
            );
        }
        let mut next_folder: Bucket = LOOSE + 1;
        let mut batch = Vec::with_capacity(items.len());
        for item in items {
            let have = known.get(&item.name).copied().filter(|_| item.is_dir);
            let key = have.unwrap_or_else(|| self.next_key.fetch_add(1, Ordering::Relaxed));
            let b = match bucket {
                Some(b) => b,
                None if item.is_dir => {
                    next_folder += 1;
                    next_folder - 1
                }
                None => LOOSE,
            };
            let (descend, cloud) = classify(item.is_dir, item.attributes, item.reparse_tag);
            if descend && have.is_none() {
                let child = dir.join(&item.name);
                if let Some(p) = self.preview {
                    p.open(b);
                }
                s.spawn(move |s| self.visit(s, child, key, b));
            }
            let entry = RawEntry {
                key,
                parent,
                kind: if item.is_dir {
                    EntryKind::Folder
                } else {
                    EntryKind::File
                },
                logical: if item.is_dir { 0 } else { item.logical },
                on_disk: self.on_disk(&item),
                cloud_placeholder: cloud,
                hardlink: self.hardlink(&item),
                exact_name: exact_name(&item.name),
                name: item.name.to_string_lossy().into_owned(),
                modified: item.modified,
            };
            if !item.is_dir
                && let Some(p) = self.preview
            {
                // As the Tree counts it: Cloud Placeholders use no space.
                p.add_file(b, if cloud { 0 } else { entry.on_disk }, entry.logical);
            }
            batch.push(entry);
        }
        self.progress
            .fetch_add(batch.len() as u64, Ordering::Relaxed);
        let mut b = lock(&self.builder);
        for e in batch {
            b.push(e);
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // A panicking worker must not make the whole Scan unusable.
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The exact UTF-16 form of a name, only when it is not valid Unicode.
fn exact_name(name: &std::ffi::OsStr) -> Option<Vec<u16>> {
    if name.to_str().is_some() {
        return None;
    }
    #[cfg(windows)]
    {
        Some(std::os::windows::ffi::OsStrExt::encode_wide(name).collect())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// What the scanned Volume's storage is like, for choosing how many threads to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Drive {
    /// True for spinning disks; None when Windows can't say.
    pub seek_penalty: Option<bool>,
    pub remote: bool,
}

/// Spinning disks get two threads (more just makes the head jump around); everything
/// else uses every core. On a network share the threads mostly wait for answers, so
/// their number has nothing to do with the cores: 16 took half as long as 8, and more
/// could keep a small NAS from its other work.
pub(crate) fn auto_threads(cores: usize, drive: Drive) -> usize {
    if drive.remote {
        16
    } else if drive.seek_penalty == Some(true) {
        2
    } else {
        cores
    }
}

fn drive(root: &Path) -> Drive {
    #[cfg(windows)]
    {
        win::drive(root)
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        Drive {
            seek_penalty: None,
            remote: false,
        }
    }
}

/// The file system of the scanned Volume, which decides whether file IDs identify Hardlinks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileSystem {
    Ntfs,
    Refs,
    /// FAT, FAT32, exFAT: their file IDs are not stable unique identities.
    Fat,
    Other,
}

impl FileSystem {
    pub(crate) fn from_name(name: &str) -> Self {
        match name.to_ascii_uppercase().as_str() {
            "NTFS" => FileSystem::Ntfs,
            "REFS" => FileSystem::Refs,
            n if n.contains("FAT") => FileSystem::Fat,
            _ => FileSystem::Other,
        }
    }
}

fn cluster_size(root: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        win::cluster_size(root)
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        None
    }
}

fn file_system(root: &Path) -> FileSystem {
    #[cfg(windows)]
    {
        win::file_system_name(root).map_or(FileSystem::Other, |n| FileSystem::from_name(&n))
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        FileSystem::Other
    }
}

/// The Hardlink identity for a file ID, or None when this file system's IDs can't be trusted.
/// NTFS IDs use only the low 64 bits; ReFS uses all 128, mixed so swapped halves differ.
pub(crate) fn hardlink_identity(fs: FileSystem, id: Option<(u64, u64)>) -> Option<u64> {
    let (low, high) = id?;
    match fs {
        FileSystem::Ntfs if high == 0 && low != 0 => Some(low),
        FileSystem::Refs if (low, high) != (0, 0) => {
            Some(low ^ high.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29))
        }
        _ => None,
    }
}

/// Many a NAS says it is NTFS but joins several disks in one share, each counting its
/// files from 1. So the same ID means the same file only if size and date agree too.
fn remote_identity(id: u64, item: &Listed) -> u64 {
    // Each step scatters all bits (as in SplitMix64) before the next number goes in, or
    // neighbouring IDs and sizes would cancel out.
    let scatter = |h: u64| {
        let h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^ (h >> 31)
    };
    let h = scatter(id);
    let h = scatter(h ^ item.logical);
    scatter(h ^ u64::from(item.modified))
}

/// Larger than any file whose data can live inside its MFT record.
const MAX_RESIDENT: u64 = 1024;

/// `cluster`: see `State::resident_check`.
fn size_on_disk(item: &Listed, cluster: Option<u64>, remote: bool) -> u64 {
    let odd = cluster.is_some_and(|c| !item.on_disk.is_multiple_of(c));
    match () {
        _ if item.is_dir => 0,
        _ if item.settled => item.on_disk,
        // A NAS that says it is NTFS may use units of its own, for files of any size.
        _ if odd && (!remote || item.logical <= MAX_RESIDENT) => 0,
        _ => item.on_disk,
    }
}

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x4_0000;
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
/// Any of these means a file's contents are not here.
const CLOUD_ATTRIBUTES: u32 =
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_OFFLINE;
/// Reparse tags with this bit "point somewhere else" (junctions, symlinks, mounted volumes).
const REPARSE_TAG_NAME_SURROGATE: u32 = 0x2000_0000;

/// Returns (descend into it, is a Cloud Placeholder).
///
/// Folders that are links to somewhere else are listed but not followed, so space is
/// never counted twice and scans cannot loop. Cloud-sync folders (OneDrive) are reparse
/// points too, but not name surrogates, so they are followed.
pub(crate) fn classify(is_dir: bool, attributes: u32, reparse_tag: u32) -> (bool, bool) {
    if is_dir {
        let is_link = attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            && reparse_tag & REPARSE_TAG_NAME_SURROGATE != 0;
        return (!is_link, false);
    }
    let cloud = attributes & CLOUD_ATTRIBUTES != 0;
    (false, cloud)
}

fn list(dir: &Path) -> std::io::Result<Vec<Listed>> {
    #[cfg(windows)]
    {
        match win::list(dir) {
            Err(win::ListError::Unsupported) => list_portable(dir),
            Err(win::ListError::Io(e)) => Err(e),
            Ok(items) => Ok(items),
        }
    }
    #[cfg(not(windows))]
    list_portable(dir)
}

/// Fallback for file systems without batched listings (e.g. FAT/exFAT, some network shares).
/// Size on Disk is not available here, so it is reported as the Logical Size.
fn list_portable(dir: &Path) -> std::io::Result<Vec<Listed>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?; // does not follow links
        let is_link = meta.file_type().is_symlink();
        out.push(Listed {
            name: entry.file_name(),
            is_dir: meta.is_dir() || (is_link && entry.path().is_dir()),
            logical: meta.len(),
            on_disk: meta.len(),
            attributes: if is_link {
                FILE_ATTRIBUTE_REPARSE_POINT
            } else {
                0
            },
            reparse_tag: if is_link {
                REPARSE_TAG_NAME_SURROGATE
            } else {
                0
            },
            file_id: None,
            modified: meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|d| u32::try_from(d.as_secs()).ok())
                .unwrap_or(0),
            settled: false,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        Drive, FileSystem, Listed, auto_threads, classify, hardlink_identity, remote_identity,
        size_on_disk,
    };

    fn file(logical: u64, on_disk: u64, modified: u32) -> Listed {
        Listed {
            name: "f".into(),
            is_dir: false,
            logical,
            on_disk,
            attributes: 0,
            reparse_tag: 0,
            file_id: None,
            modified,
            settled: false,
        }
    }

    #[test]
    fn odd_sizes_mean_inside_the_mft_only_where_that_can_be() {
        let c = Some(4096);
        assert_eq!(size_on_disk(&file(700, 704, 1), c, false), 0);
        assert_eq!(size_on_disk(&file(700, 704, 1), c, true), 0);
        assert_eq!(size_on_disk(&file(9000, 8192, 1), c, true), 8192);
        // A NAS that compresses, or counts in 512-byte blocks.
        assert_eq!(
            size_on_disk(&file(9_000_000, 5_000_704, 1), c, true),
            5_000_704
        );
        assert_eq!(size_on_disk(&file(700, 704, 1), None, false), 704);
    }

    #[test]
    fn on_a_share_the_same_id_is_the_same_file_only_with_the_same_size_and_date() {
        let id = |logical, modified| remote_identity(77, &file(logical, 0, modified));
        assert_eq!(id(5000, 9), id(5000, 9));
        assert_ne!(id(5000, 9), id(5001, 9));
        assert_ne!(id(5000, 9), id(5000, 8));
        assert_ne!(id(5000, 9), remote_identity(78, &file(5000, 0, 9)));
        // Files made together have neighbouring IDs, like sizes and the same date.
        let mut seen = std::collections::HashSet::new();
        for i in 0..200 {
            for logical in 0..200 {
                assert!(seen.insert(remote_identity(i, &file(logical, 0, 9))));
            }
        }
    }

    #[test]
    #[ignore = "prints what this machine's drives report; run with --ignored --nocapture"]
    fn print_local_drives() {
        for d in ["C:\\", "D:\\"] {
            let p = std::path::Path::new(d);
            if p.exists() {
                println!("{d} {:?} {:?}", super::drive(p), super::file_system(p));
            }
        }
    }

    #[test]
    fn spinning_disks_get_two_threads_so_the_head_does_not_thrash() {
        assert_eq!(
            auto_threads(
                16,
                Drive {
                    seek_penalty: Some(true),
                    remote: false
                }
            ),
            2
        );
    }

    #[test]
    fn ssds_and_unknown_drives_use_every_core() {
        assert_eq!(
            auto_threads(
                16,
                Drive {
                    seek_penalty: Some(false),
                    remote: false
                }
            ),
            16
        );
        assert_eq!(
            auto_threads(
                16,
                Drive {
                    seek_penalty: None,
                    remote: false
                }
            ),
            16
        );
    }

    #[test]
    fn network_shares_get_the_same_few_threads_on_any_computer() {
        assert_eq!(
            auto_threads(
                32,
                Drive {
                    seek_penalty: None,
                    remote: true
                }
            ),
            16
        );
        assert_eq!(
            auto_threads(
                4,
                Drive {
                    seek_penalty: None,
                    remote: true
                }
            ),
            16
        );
    }

    #[test]
    fn ntfs_file_ids_are_trusted_only_when_valid() {
        assert_eq!(
            hardlink_identity(FileSystem::Ntfs, Some((0x0005_0000_0000_1234, 0))),
            Some(0x0005_0000_0000_1234)
        );
        assert_eq!(hardlink_identity(FileSystem::Ntfs, Some((0, 0))), None);
        assert_eq!(
            hardlink_identity(FileSystem::Ntfs, Some((7, 1))),
            None,
            "NTFS ids never use the high half"
        );
        assert_eq!(hardlink_identity(FileSystem::Ntfs, None), None);
    }

    #[test]
    fn refs_ids_use_all_128_bits() {
        let a = hardlink_identity(FileSystem::Refs, Some((1, 2)));
        let b = hardlink_identity(FileSystem::Refs, Some((2, 1)));
        assert!(a.is_some() && b.is_some());
        assert_ne!(
            a, b,
            "ids that differ only by swapped halves must not merge"
        );
        assert_eq!(hardlink_identity(FileSystem::Refs, Some((0, 0))), None);
    }

    #[test]
    fn fat_exfat_and_unknown_file_systems_have_no_hardlinks() {
        for fs in [FileSystem::Fat, FileSystem::Other] {
            assert_eq!(hardlink_identity(fs, Some((42, 0))), None);
        }
    }

    #[test]
    fn file_system_names_are_recognised() {
        assert_eq!(FileSystem::from_name("NTFS"), FileSystem::Ntfs);
        assert_eq!(FileSystem::from_name("ReFS"), FileSystem::Refs);
        assert_eq!(FileSystem::from_name("exFAT"), FileSystem::Fat);
        assert_eq!(FileSystem::from_name("FAT32"), FileSystem::Fat);
        assert_eq!(FileSystem::from_name("9P"), FileSystem::Other);
    }

    const MOUNT_POINT: u32 = 0xA000_0003;
    const SYMLINK: u32 = 0xA000_000C;
    const CLOUD: u32 = 0x9000_001A;

    #[test]
    fn junctions_and_symlinks_are_not_followed_but_cloud_folders_are() {
        assert_eq!(classify(true, 0x10, 0), (true, false));
        assert_eq!(classify(true, 0x410, MOUNT_POINT), (false, false));
        assert_eq!(classify(true, 0x410, SYMLINK), (false, false));
        assert_eq!(classify(true, 0x410, CLOUD), (true, false));
    }

    #[test]
    fn online_only_files_are_cloud_placeholders() {
        assert_eq!(classify(false, 0x20, 0), (false, false));
        assert_eq!(classify(false, 0x40_0400, CLOUD), (false, true));
        assert_eq!(classify(false, 0x1000, 0), (false, true));
    }
}
