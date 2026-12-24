//! Duplicate files in a Scan: files of the same size, then a quick fingerprint of
//! their head, middle and tail ("probable" duplicates), then, on request, an exact
//! hash of all their content. Hardlinks are one file, never duplicates of each other;
//! Cloud Placeholders are never read (that would download them).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

mod delete;
mod known;

pub use delete::{Judge, Keep, carry, extra_copies, plan, remap, verify_copy};
pub use known::Fingerprints;
use rayon::prelude::*;
use shifttree_core::{EntryId, EntryKind, SizeKind, Tree};

/// Bytes read from each of a file's head, middle and tail for its fingerprint.
const SAMPLE: u64 = 64 << 10;
/// Files are read by one thread per processor, up to this many. Nearly all the time goes
/// to opening them (antivirus checks each file then, about 60 ms of processor work), so
/// more threads than processors gain nothing.
const MAX_THREADS: usize = 16;

pub struct Options<'a> {
    /// Smaller files are not looked at.
    pub min_size: u64,
    /// Set to stop; `find` then returns nothing.
    pub cancel: &'a AtomicBool,
    /// Fingerprints from earlier searches; files unchanged since are not opened again.
    /// This search's are added, also when it is stopped.
    pub known: &'a Fingerprints,
}

/// Files with the same content (as far as checked).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DupGroup {
    /// Each file's size (logical).
    pub size: u64,
    pub files: Vec<EntryId>,
    /// Every byte was compared; otherwise only the fingerprint matched ("probable").
    pub exact: bool,
}

impl DupGroup {
    /// What deleting all copies but one would free.
    pub fn wasted(&self) -> u64 {
        self.size * (self.files.len() as u64).saturating_sub(1)
    }
}

/// Files of at least `min_size` that share their size with another, grouped, biggest
/// size first. Folders, empty files, Cloud Placeholders and the extra names of
/// Hardlinks are left out, and so is what is already in the Recycle Bin.
pub fn same_size(tree: &Tree, min_size: u64) -> Vec<Vec<EntryId>> {
    let mut by_size: HashMap<u64, Vec<EntryId>> = HashMap::new();
    for i in 0..tree.len() as u32 {
        let Some(e) = tree.entry(i) else { continue };
        let size = tree.size(e, SizeKind::Logical);
        if tree.kind(e) != EntryKind::File
            || size == 0
            || size < min_size
            || tree.is_cloud_placeholder(e)
            || tree.hardlink_primary(e).is_some()
            || in_recycle_bin(tree, e)
        {
            continue;
        }
        by_size.entry(size).or_default().push(e);
    }
    let mut groups: Vec<(u64, Vec<EntryId>)> =
        by_size.into_iter().filter(|(_, v)| v.len() > 1).collect();
    groups.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
    groups.into_iter().map(|(_, v)| v).collect()
}

/// It is in the drive's Recycle Bin: no copy to count on, and none to delete.
fn in_recycle_bin(tree: &Tree, e: EntryId) -> bool {
    let mut top = e;
    while let Some(p) = tree.parent(top).filter(|&p| p != tree.root()) {
        top = p;
    }
    top != e && tree.name(top).eq_ignore_ascii_case("$Recycle.Bin")
}

/// Probable duplicates: same size and same fingerprint. Files that can't be read are
/// left out. `progress` hears (files read, files to read). Biggest savings first.
pub fn find(
    tree: &Tree,
    opts: &Options<'_>,
    progress: &mut dyn FnMut(usize, usize),
) -> Vec<DupGroup> {
    let candidates = same_size(tree, opts.min_size);
    let files: Vec<EntryId> = candidates.iter().flatten().copied().collect();
    let total = files.len();
    let threads = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .clamp(4, MAX_THREADS);
    let mut prints: HashMap<EntryId, [u8; 32]> = HashMap::with_capacity(total);
    let next = AtomicUsize::new(0);
    let (send, results) = mpsc::channel();
    std::thread::scope(|s| {
        for _ in 0..threads {
            let (send, next, files) = (send.clone(), &next, &files);
            s.spawn(move || {
                while !opts.cancel.load(Ordering::Relaxed) {
                    let Some(&e) = files.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    let size = tree.size(e, SizeKind::Logical);
                    let print = opts.known.fingerprint(&tree.os_path(e), size).ok();
                    if send.send((e, print)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(send);
        for (done, (e, print)) in results.iter().enumerate() {
            if let Some(p) = print {
                prints.insert(e, p);
            }
            progress(done + 1, total);
        }
    });
    if opts.cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for group in candidates {
        let size = tree.size(group[0], SizeKind::Logical);
        let mut by_print: HashMap<[u8; 32], Vec<EntryId>> = HashMap::new();
        for e in group {
            if let Some(p) = prints.get(&e) {
                by_print.entry(*p).or_default().push(e);
            }
        }
        for (_, files) in by_print {
            if files.len() > 1 {
                out.push(DupGroup {
                    size,
                    files,
                    exact: size <= 3 * SAMPLE,
                });
            }
        }
    }
    sort_groups(&mut out);
    out
}

/// Compares every byte of a group's files: the groups of those that really are the
/// same (none if no two are). Files that can't be read are left out.
pub fn confirm(tree: &Tree, group: &DupGroup) -> Vec<DupGroup> {
    let hashes: Vec<(EntryId, Option<[u8; 32]>)> = group
        .files
        .par_iter()
        .map(|&e| (e, full_hash(&tree.os_path(e)).ok()))
        .collect();
    let mut by_hash: HashMap<[u8; 32], Vec<EntryId>> = HashMap::new();
    for (e, h) in hashes {
        if let Some(h) = h {
            by_hash.entry(h).or_default().push(e);
        }
    }
    let mut out: Vec<DupGroup> = by_hash
        .into_values()
        .filter(|f| f.len() > 1)
        .map(|files| DupGroup {
            size: group.size,
            files,
            exact: true,
        })
        .collect();
    sort_groups(&mut out);
    out
}

/// Biggest savings first (and each group's files in a fixed order).
pub fn sort_groups(groups: &mut [DupGroup]) {
    for g in groups.iter_mut() {
        g.files.sort_unstable();
    }
    groups.sort_by(|a, b| {
        b.wasted()
            .cmp(&a.wasted())
            .then(b.size.cmp(&a.size))
            .then(a.files.cmp(&b.files))
    });
}

/// BLAKE3 of the size and the head, middle and tail of the file (all of it when small).
fn fingerprint(f: &mut File, size: u64) -> std::io::Result<[u8; 32]> {
    let mut h = blake3::Hasher::new();
    h.update(&size.to_le_bytes());
    if size <= 3 * SAMPLE {
        std::io::copy(f, &mut h)?;
    } else {
        let mut buf = vec![0u8; SAMPLE as usize];
        for at in [0, size / 2 - SAMPLE / 2, size - SAMPLE] {
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut buf)?;
            h.update(&buf);
        }
    }
    Ok(*h.finalize().as_bytes())
}

fn full_hash(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut h = blake3::Hasher::new();
    h.update_reader(File::open(path)?)?;
    Ok(*h.finalize().as_bytes())
}
