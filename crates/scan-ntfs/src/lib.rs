//! Fast Scan: reads an NTFS volume's `$MFT` directly (ADR 0004).
//!
//! Parsing, the parallel read and the directory index come from `ntfs-ng`; this
//! crate turns its file table into a ShiftTree [`Tree`] under ShiftTree's size rules
//! (ADR 0007), which the Walk Scan follows too:
//!
//! - Size on Disk is the clusters really allocated (compressed and sparse files
//!   included); data stored inside the MFT record uses none and counts 0.
//! - Named alternate data streams are not counted.
//! - Cloud Placeholders count 0 on disk.
//! - A file with several names is a Hardlink group, credited once by the Tree.
//! - Windows' own metadata files (records 0–15 and `$Extend`) are not shown.
//!
//! [`scan_volume`] works on any source (tests use images built in memory);
//! `fast_scan` (Windows) opens a live drive and fills the gaps `$MFT` alone leaves.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use ntfs_ng::files::{FileBatch, FileOptions, FileProjection, FileTable, Files, file_flags};
use ntfs_ng::index::{DirectoryIndex, IndexBuilder, NONE};
use ntfs_ng::mft::Mft;
use ntfs_ng::record::FileReference;
use ntfs_ng::scan::{Chunk, Entry, Projection, Scan};
use ntfs_ng::source::ReadAt;
use ntfs_ng::value::{file_attributes, tags};
use ntfs_ng::volume::Volume;
use shifttree_core::{EntryKind, RawEntry, Tree, TreeBuilder, TreeError};

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::{fast_scan, is_elevated};

/// The root directory's record.
const ROOT_RECORD: u64 = 5;
/// Records 0–15 are Windows' own metadata files.
const FIRST_USER_RECORD: u64 = 16;
/// Not a real key: Entries given it as parent go to `<Orphaned files>`.
const ORPHAN_KEY: u64 = u64::MAX;
/// Larger than any file whose data can live inside its MFT record.
const MAX_RESIDENT: u64 = 1024;

#[derive(Debug, Clone, Default)]
pub struct FastOptions {
    /// Worker threads; 0 lets `ntfs-ng` use one per core.
    pub threads: usize,
    pub cancel: Arc<AtomicBool>,
    /// MFT records read so far.
    pub progress: Arc<AtomicU64>,
    /// MFT records to read in all; set as the Scan starts.
    pub total: Arc<AtomicU64>,
}

#[derive(Debug)]
pub struct FastResult {
    pub tree: Tree,
    /// MFT records that were damaged (torn writes, bad signatures) or unreadable and so skipped.
    pub damaged: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum FastError {
    #[error("Scan cancelled")]
    Cancelled,
    #[error("not an NTFS volume ({0})")]
    NotNtfs(String),
    #[error("could not read the volume: {0}")]
    Io(String),
    #[error("Fast Scan reads whole drives only, not {0}")]
    NotADrive(String),
    #[error("Fast Scan needs admin rights")]
    NeedsAdmin,
    #[error("Windows refused to open the drive even with admin rights: {0}")]
    AccessDenied(String),
    #[error("the MFT could not be read: {0}")]
    Mft(String),
    #[error(transparent)]
    Tree(#[from] TreeError),
}

impl From<ntfs_ng::Error> for FastError {
    fn from(e: ntfs_ng::Error) -> Self {
        match e {
            ntfs_ng::Error::Cancelled => FastError::Cancelled,
            ntfs_ng::Error::Io(e) => FastError::Io(e.to_string()),
            e => FastError::Mft(e.to_string()),
        }
    }
}

/// A file whose size or name `$MFT` alone may not give exactly, offered to a
/// [`Fixer`] before it goes into the Tree.
pub struct Candidate<'a> {
    pub entry: &'a mut RawEntry,
    /// The size may be wrong: compressed by Windows (WOF) or not stored in the record.
    pub check_size: bool,
    /// The name could not be decoded exactly (it is not valid Unicode).
    pub check_name: bool,
    path: &'a dyn Fn() -> String,
}

impl Candidate<'_> {
    /// The file's full path, e.g. `C:\Windows\notepad.exe` (built only when asked for).
    pub fn path(&self) -> String {
        (self.path)()
    }
}

/// Fills a gap `$MFT` leaves (see [`Candidate`]).
pub type Fixer<'a> = &'a mut dyn FnMut(Candidate<'_>);

/// Fast Scan of the NTFS volume in `source` (a raw device or an image). `volume`
/// names the Tree's root, e.g. `C:`.
pub fn scan_volume<S: ReadAt>(
    source: S,
    volume: &str,
    opts: &FastOptions,
) -> Result<FastResult, FastError> {
    let vol = Volume::open(source).map_err(|e| match e {
        ntfs_ng::Error::Io(e) => FastError::Io(e.to_string()),
        e => FastError::NotNtfs(e.to_string()),
    })?;
    scan_mft(vol.mft(), volume, opts, None, &mut |_| {})
}

/// Fast Scan of an already opened `$MFT`. `in_use` is `$MFT`'s `$BITMAP`, when
/// known, so free records are not read.
pub fn scan_mft<S: ReadAt>(
    mft: &Mft<S>,
    volume: &str,
    opts: &FastOptions,
    in_use: Option<&[u8]>,
    fix: Fixer<'_>,
) -> Result<FastResult, FastError> {
    opts.total.store(mft.records(), Ordering::Relaxed);
    let (files, damaged) = read_files(mft, opts, in_use)?;
    if opts.cancel.load(Ordering::Relaxed) {
        return Err(FastError::Cancelled);
    }
    let tree = build_tree(&files, volume, mft.records(), opts.threads, damaged, fix)?;
    Ok(FastResult { tree, damaged })
}

/// `Files::scan`, with damaged and unreadable records counted.
fn read_files<S: ReadAt>(
    mft: &Mft<S>,
    opts: &FastOptions,
    in_use: Option<&[u8]>,
) -> Result<(Files, u64), FastError> {
    let options = FileOptions::LIVE;
    let projection = Counting {
        inner: FileProjection { options },
        damaged: AtomicU64::new(0),
    };
    let mut scan = Scan::new(mft)
        .threads(opts.threads)
        .cancel(&opts.cancel)
        .progress(&opts.progress)
        .ordered(false);
    if let Some(bitmap) = in_use {
        scan = scan.in_use(bitmap);
    }
    let mut batches: Vec<FileBatch> = Vec::new();
    let mut builder = IndexBuilder::new();
    scan.run(&projection, |_: Chunk, mut batch: FileBatch| {
        builder.push(std::mem::take(&mut batch.directories));
        batches.push(batch);
        ControlFlow::Continue(())
    })?;
    let records = mft.records();
    let (index, table) = std::thread::scope(|s| {
        let index = s.spawn(|| builder.build(records, options.policy));
        let table = FileTable::build(batches);
        (index.join(), table)
    });
    let index = index.map_err(|_| FastError::Mft("building the directory index failed".into()))?;
    Ok((
        Files { table, index },
        projection.damaged.load(Ordering::Relaxed),
    ))
}

/// Counts the records the inner projection cannot use.
struct Counting<P> {
    inner: P,
    damaged: AtomicU64,
}

impl<P: Projection> Projection for Counting<P> {
    type Output = P::Output;
    type Scratch = P::Scratch;

    fn scratch(&self) -> Self::Scratch {
        self.inner.scratch()
    }
    fn begin(&self, scratch: &mut Self::Scratch, chunk: Chunk) -> Self::Output {
        self.inner.begin(scratch, chunk)
    }
    fn entry(
        &self,
        output: &mut Self::Output,
        scratch: &mut Self::Scratch,
        number: u64,
        entry: Entry<'_>,
    ) {
        if matches!(entry, Entry::Damaged { .. } | Entry::Unreadable(_)) {
            self.damaged.fetch_add(1, Ordering::Relaxed);
        }
        self.inner.entry(output, scratch, number, entry);
    }
    fn end(&self, output: &mut Self::Output, scratch: &mut Self::Scratch) {
        self.inner.end(output, scratch);
    }
}

fn build_tree(
    files: &Files,
    volume: &str,
    records: u64,
    threads: usize,
    damaged: u64,
    fix: Fixer<'_>,
) -> Result<Tree, FastError> {
    let table = &files.table;
    let parents = files.parents(threads.max(1));

    // Names per file: a file with more than one is a Hardlink group.
    let mut names = vec![0u8; table.len()];
    for (_, link) in table.links() {
        if !link.alias {
            let n = &mut names[link.file as usize];
            *n = n.saturating_add(1);
        }
    }

    let mut builder = TreeBuilder::new(volume, ROOT_RECORD);
    for (id, link) in table.links() {
        if link.alias {
            continue;
        }
        let Some(file) = table.file(link.file) else {
            continue;
        };
        if file.record == ROOT_RECORD || is_metadata(link.parent.record) {
            continue;
        }
        let dir = parents.get(id as usize).copied().unwrap_or(NONE);
        let parent = if dir == NONE {
            if under_metadata(&files.index, link.parent) {
                continue;
            }
            ORPHAN_KEY
        } else {
            files.index.reference(dir).map_or(ORPHAN_KEY, |r| r.record)
        };
        let is_dir = file.is_directory();
        let cloud = !is_dir
            && is_cloud_placeholder(
                file.attributes,
                file.flags,
                file.reparse_tag,
                file.size,
                file.allocated,
            );
        let logical = if is_dir { 0 } else { file.size };
        let on_disk = if is_dir || file.flags & file_flags::NON_RESIDENT == 0 {
            0
        } else {
            file.allocated
        };
        let mut entry = RawEntry {
            // Folders are keyed by record (they are parents); file names by a number past every record.
            key: if is_dir {
                file.record
            } else {
                records + u64::from(id)
            },
            parent,
            name: link.name.to_owned(),
            exact_name: None,
            kind: if is_dir {
                EntryKind::Folder
            } else {
                EntryKind::File
            },
            logical,
            on_disk,
            cloud_placeholder: cloud,
            hardlink: (!is_dir && names[link.file as usize] > 1)
                // The same identity folder listings give, so Instant Rescan can match them.
                .then(|| file.reference().to_u64()),
            modified: scan_walk::sys::unix_seconds(file.times.modified).unwrap_or(0),
        };
        let check_size = !is_dir
            && !cloud
            && ((on_disk == 0 && logical > MAX_RESIDENT)
                || file.flags & file_flags::SIZE_FROM_NAME != 0);
        let check_name = link.name.contains('\u{FFFD}');
        if check_size || check_name {
            let path = || {
                let mut p = String::from(volume);
                if dir != NONE {
                    let d = files.index.path(dir, '\\');
                    let d = d.trim_start_matches(['.', '\\']);
                    if !d.is_empty() {
                        p.push('\\');
                        p.push_str(d);
                    }
                }
                p.push('\\');
                p.push_str(link.name);
                p
            };
            fix(Candidate {
                entry: &mut entry,
                check_size,
                check_name,
                path: &path,
            });
        }
        builder.push(entry);
    }
    if damaged > 0 {
        // A damaged record can't be placed, so no one folder can be blamed.
        builder.mark_incomplete(ROOT_RECORD);
    }
    Ok(builder.finish()?)
}

fn is_metadata(record: u64) -> bool {
    record < FIRST_USER_RECORD && record != ROOT_RECORD
}

/// Whether a parent reference leads into Windows' metadata (e.g. `$Extend\$RmMetadata`).
fn under_metadata(index: &DirectoryIndex, parent: FileReference) -> bool {
    if is_metadata(parent.record) {
        return true;
    }
    let mut dir = index.directory(parent.record);
    for _ in 0..1024 {
        let Some(d) = dir else { return false };
        match index.parent_reference(d) {
            Some(r) if is_metadata(r.record) => return true,
            Some(r) if r.record == ROOT_RECORD => return false,
            Some(r) => dir = index.directory(r.record),
            None => return false,
        }
    }
    false
}

/// Whether a file's contents live in a cloud service (Size on Disk 0).
///
/// A file is offline (moved to remote storage), or carries a cloud files reparse tag
/// and has not been downloaded in full: fewer clusters than its length. OneDrive keeps
/// the tag on files kept on this device, and those use their space like any file.
/// The "recall" attribute bits Windows reports in folder listings are not used: in the
/// MFT, 0x40000 means something else and is set on almost every file.
fn is_cloud_placeholder(
    attributes: u32,
    flags: u16,
    reparse_tag: u32,
    size: u64,
    allocated: u64,
) -> bool {
    let tagged = flags & file_flags::REPARSE_POINT != 0 && tags::is_cloud(reparse_tag);
    let not_all_here = flags & file_flags::NON_RESIDENT != 0
        && flags & file_flags::COMPRESSED == 0
        && allocated < size;
    attributes & file_attributes::OFFLINE != 0 || (tagged && not_all_here)
}

#[cfg(test)]
mod tests {
    use super::is_cloud_placeholder;
    use ntfs_ng::files::file_flags::{NON_RESIDENT, REPARSE_POINT};

    /// What Windows 11 stores in the MFT for an ordinary file: 0x40000 is set, and it
    /// does not mean "recall on open" there (seen on 2.5 million of D:'s 2.8 million files).
    const ORDINARY: u32 = 0x0004_0020;
    const CLOUD_TAG: u32 = 0x9000_001A;
    const TAGGED: u16 = REPARSE_POINT | NON_RESIDENT;
    /// `_pywrap_tensorflow_common.dll` in OneDrive on the C: drive.
    const SIZE: u64 = 990_479_872;
    const CLUSTERS: u64 = 990_482_432;

    #[test]
    fn ordinary_files_are_not_cloud_placeholders() {
        assert!(!is_cloud_placeholder(
            ORDINARY,
            NON_RESIDENT,
            0,
            SIZE,
            CLUSTERS
        ));
        assert!(!is_cloud_placeholder(
            0x0040_0020,
            NON_RESIDENT,
            0,
            SIZE,
            CLUSTERS
        ));
    }

    #[test]
    fn an_online_only_file_is_a_placeholder() {
        assert!(is_cloud_placeholder(ORDINARY, TAGGED, CLOUD_TAG, SIZE, 0));
        assert!(is_cloud_placeholder(ORDINARY, TAGGED, 0x9000_601A, SIZE, 0));
        assert!(
            is_cloud_placeholder(ORDINARY, TAGGED, CLOUD_TAG, SIZE, 1 << 20),
            "partly downloaded"
        );
    }

    #[test]
    fn a_downloaded_cloud_file_uses_its_space() {
        // OneDrive keeps the cloud tag on files kept on this device.
        assert!(!is_cloud_placeholder(
            ORDINARY, TAGGED, CLOUD_TAG, SIZE, CLUSTERS
        ));
        assert!(
            !is_cloud_placeholder(ORDINARY, REPARSE_POINT, CLOUD_TAG, 300, 300),
            "small, in the record"
        );
    }

    #[test]
    fn other_reparse_points_and_offline_files() {
        assert!(
            !is_cloud_placeholder(ORDINARY, TAGGED, 0x8000_0017, SIZE, 0),
            "WOF is not cloud"
        );
        assert!(
            is_cloud_placeholder(0x1000, NON_RESIDENT, 0, SIZE, 0),
            "offline (moved to remote storage)"
        );
    }
}
