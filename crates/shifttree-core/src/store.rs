//! Where Snapshots live on disk, and Retention. See docs/adr/0006.
//!
//! One file per Snapshot, named `<volume>@<taken_at>.snap` (or `….pinned.snap` for a
//! Pinned Snapshot), where `<volume>` is the Volume with every character outside
//! `[A-Za-z0-9]` written as `%XX`. Keeping the pin in the name makes pinning one
//! atomic rename, with no index file to fall out of step.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use crate::snapshot::{Snapshot, SnapshotError};
use crate::tree::Tree;

const EXT: &str = "snap";
const PINNED: &str = ".pinned";
const NOTE: &str = "note";
/// A larger note is damaged.
const MAX_NOTE: u64 = 64 << 20;

/// Which Snapshots are deleted automatically. Pinned Snapshots are never deleted
/// and do not count towards either limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retention {
    pub per_volume: usize,
    pub total_bytes: u64,
}

impl Default for Retention {
    fn default() -> Self {
        // The newest to open, and the one before it to compare with: nothing shows more.
        Self {
            per_volume: 2,
            total_bytes: 512 << 20,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotInfo {
    pub volume: String,
    pub taken_at: u64,
    pub bytes: u64,
    pub pinned: bool,
    file: PathBuf,
}

type FreeSpace = Box<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

pub struct LocalSnapshotStore {
    dir: PathBuf,
    retention: Retention,
    /// Bytes to leave free on the store's drive, and how to ask its free space.
    keep_free: Option<(u64, FreeSpace)>,
}

/// A Snapshot is assumed this big when there is no earlier one of its Volume.
const FIRST_GUESS: u64 = 64 << 20;

impl LocalSnapshotStore {
    pub fn open(dir: impl Into<PathBuf>, retention: Retention) -> Result<Self, SnapshotError> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            retention,
            keep_free: None,
        })
    }

    /// Saves only while the drive keeps at least `bytes` free afterwards (guessing the
    /// new Snapshot's size from the last one of its Volume). `free` reports a folder's
    /// free space, or None when unknown (then it saves).
    pub fn keeping_free(
        mut self,
        bytes: u64,
        free: impl Fn(&Path) -> Option<u64> + Send + Sync + 'static,
    ) -> Self {
        self.keep_free = Some((bytes, Box::new(free)));
        self
    }

    /// Writes the Snapshot (atomically: a crash never leaves half a file), then applies Retention.
    pub fn save(&self, snap: &Snapshot) -> Result<SnapshotInfo, SnapshotError> {
        self.save_tree(&snap.tree, snap.taken_at)
    }

    /// [`Self::save`] for a Tree that is in use, without copying it.
    pub fn save_tree(&self, tree: &Tree, taken_at: u64) -> Result<SnapshotInfo, SnapshotError> {
        if let Some((keep, free_of)) = &self.keep_free
            && let Some(free) = free_of(&self.dir)
        {
            let guess = self
                .list(tree.volume())?
                .first()
                .map_or(FIRST_GUESS, |i| i.bytes);
            if free < keep.saturating_add(guess) {
                return Err(SnapshotError::NoRoom { free });
            }
        }
        let name = format!("{}@{}.{EXT}", encode(tree.volume()), taken_at);
        let path = self.dir.join(&name);
        let tmp = self.dir.join(format!("{name}.tmp"));
        {
            let mut w = BufWriter::new(File::create(&tmp)?);
            Snapshot::write_tree(tree, taken_at, &mut w)?;
            w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        }
        fs::rename(&tmp, &path)?;
        let saved = self
            .info(&path)
            .ok_or(SnapshotError::Corrupt("saved file name"))?;
        self.apply_retention(&saved.file)?;
        Ok(saved)
    }

    /// Deletes the oldest unpinned Snapshots: first those over `per_volume` for their
    /// Volume, then across all Volumes until the total fits `total_bytes`. The Snapshot
    /// just saved is never deleted.
    fn apply_retention(&self, just_saved: &Path) -> Result<(), SnapshotError> {
        let mut unpinned: Vec<_> = self.all()?.into_iter().filter(|i| !i.pinned).collect();
        unpinned.sort_by_key(|i| std::cmp::Reverse(i.taken_at));

        let mut kept = Vec::new();
        let mut per_volume: std::collections::HashMap<String, usize> = Default::default();
        for info in unpinned {
            let n = per_volume
                .entry(info.volume.to_ascii_lowercase())
                .or_default();
            if *n < self.retention.per_volume || info.file == just_saved {
                *n += 1;
                kept.push(info);
            } else {
                fs::remove_file(&info.file)?;
            }
        }

        let mut total: u64 = kept.iter().map(|i| i.bytes).sum();
        for info in kept.iter().rev() {
            if total <= self.retention.total_bytes {
                break;
            }
            if info.file != just_saved {
                fs::remove_file(&info.file)?;
                total -= info.bytes;
            }
        }
        Ok(())
    }

    /// Snapshots of one Volume (named in any letter case, as Windows does), newest first.
    pub fn list(&self, volume: &str) -> Result<Vec<SnapshotInfo>, SnapshotError> {
        let mut all: Vec<_> = self
            .all()?
            .into_iter()
            .filter(|i| i.volume.eq_ignore_ascii_case(volume))
            .collect();
        all.sort_by_key(|i| std::cmp::Reverse(i.taken_at));
        Ok(all)
    }

    /// Every Snapshot of every Volume, newest first.
    pub fn list_all(&self) -> Result<Vec<SnapshotInfo>, SnapshotError> {
        let mut all = self.all()?;
        all.sort_by_key(|i| std::cmp::Reverse(i.taken_at));
        Ok(all)
    }

    /// Pins or unpins a Snapshot; returns its updated info.
    pub fn set_pinned(
        &self,
        info: &SnapshotInfo,
        pinned: bool,
    ) -> Result<SnapshotInfo, SnapshotError> {
        let pin = if pinned { PINNED } else { "" };
        let name = format!("{}@{}{pin}.{EXT}", encode(&info.volume), info.taken_at);
        let to = self.dir.join(name);
        if to != info.file {
            fs::rename(&info.file, &to)?;
        }
        self.info(&to)
            .ok_or(SnapshotError::Corrupt("renamed file name"))
    }

    /// Keeps `note` beside a Snapshot, for whoever opens it. There is one per Volume, so
    /// it replaces that of an earlier Snapshot: `<volume>.note`, one zstd frame (with
    /// checksum) of the Snapshot's `taken_at` and the note.
    pub fn set_note(&self, info: &SnapshotInfo, note: &[u8]) -> Result<(), SnapshotError> {
        let path = self.note_path(&info.volume);
        let tmp = path.with_extension("note.tmp");
        {
            let mut z = zstd::Encoder::new(File::create(&tmp)?, 3)?;
            z.include_checksum(true)?;
            z.write_all(&info.taken_at.to_le_bytes())?;
            z.write_all(note)?;
            z.finish()?.sync_all()?;
        }
        Ok(fs::rename(&tmp, &path)?)
    }

    /// The note kept with exactly this Snapshot, if it is there and undamaged.
    pub fn note(&self, info: &SnapshotInfo) -> Option<Vec<u8>> {
        let file = File::open(self.note_path(&info.volume)).ok()?;
        let mut all = Vec::new();
        zstd::Decoder::new(file)
            .ok()?
            .take(MAX_NOTE)
            .read_to_end(&mut all)
            .ok()?;
        let note = (all.len() >= 8).then(|| all.split_off(8))?;
        (all == info.taken_at.to_le_bytes()).then_some(note)
    }

    fn note_path(&self, volume: &str) -> PathBuf {
        // One file however the Volume's letters are cased.
        let name = encode(&volume.to_ascii_lowercase());
        self.dir.join(format!("{name}.{NOTE}"))
    }

    pub fn load(&self, info: &SnapshotInfo) -> Result<Snapshot, SnapshotError> {
        Snapshot::read_from(BufReader::new(File::open(&info.file)?))
    }

    fn all(&self) -> Result<Vec<SnapshotInfo>, SnapshotError> {
        let mut out = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            if let Some(info) = self.info(&entry?.path()) {
                out.push(info);
            }
        }
        Ok(out)
    }

    fn info(&self, path: &Path) -> Option<SnapshotInfo> {
        if path.extension()? != EXT {
            return None;
        }
        let stem = path.file_stem()?.to_str()?;
        let (stem, pinned) = match stem.strip_suffix(PINNED) {
            Some(s) => (s, true),
            None => (stem, false),
        };
        let (vol, at) = stem.rsplit_once('@')?;
        Some(SnapshotInfo {
            volume: decode(vol)?,
            taken_at: at.parse().ok()?,
            bytes: fs::metadata(path).ok()?.len(),
            pinned,
            file: path.to_path_buf(),
        })
    }
}

fn encode(volume: &str) -> String {
    let mut s = String::new();
    for b in volume.bytes() {
        if b.is_ascii_alphanumeric() {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

fn decode(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}
