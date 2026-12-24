//! Snapshot: a saved, timestamped Tree. See docs/adr/0006.
//!
//! File layout:
//! ```text
//! "SHFTSNAP"  8 bytes magic
//! version     u16 LE
//! reserved    u16 (zero)
//! body        one zstd frame (with checksum) holding the columns below, little-endian
//! ```
//! Body: taken_at u64 · volume (u32 len + utf8) · n u32 · names (u32 len + utf8)
//! · name_len u32×n · kind/flags u8×n · parent u32×n · logical u64×n · on_disk u64×n
//! · files u64×n · hardlink pairs (u32 m + (u32, u32)×m)
//! · exact names (u32 k + (u32 entry, u32 units, u16×units)×k), version 2 and later
//! · child order u32×(n-1): every non-root Entry, grouped by parent (ascending),
//!   each group in display order, version 3 and later; older versions re-sort on load
//! · modified u32×n (Unix seconds, 0 unknown; a folder's is the newest inside it),
//!   version 5 and later; older versions load as unknown
//! · hardlink identities (u32 m + (u32 primary, u64 identity)×m), version 6 and later
//!
//! kind/flags: 0x80 folder · 0x01 Cloud Placeholder · 0x02 Unreadable and 0x04
//! Incomplete (version 4 and later; earlier versions never set them)

use std::io::{Read, Write};

use crate::tree::{CLOUD, EntryKind, INCOMPLETE, NONE, Tree, UNREADABLE};

const MAGIC: &[u8; 8] = b"SHFTSNAP";
const VERSION: u16 = 6;
const FOLDER_BIT: u8 = 0x80;
/// Refuse to decompress more than this, so a damaged file cannot exhaust memory.
const MAX_BODY: u64 = 16 << 30;
/// Nor more than this many times the compressed bytes read so far (plus
/// [`BODY_FLOOR`]): real Snapshots compress far less, a "zip bomb" far more.
const MAX_RATIO: u64 = 1024;
const BODY_FLOOR: u64 = 64 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// When the Scan finished, in Unix seconds.
    pub taken_at: u64,
    pub tree: Tree,
}

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("not a ShiftTree snapshot")]
    NotASnapshot,
    #[error("snapshot format version {0} is newer than this app understands")]
    UnsupportedVersion(u16),
    #[error("snapshot is damaged: {0}")]
    Corrupt(&'static str),
    #[error("only {} MB would be left free on the drive", free >> 20)]
    NoRoom { free: u64 },
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl Snapshot {
    pub fn write_to(&self, w: impl Write) -> Result<(), SnapshotError> {
        Self::write_tree(&self.tree, self.taken_at, w)
    }

    /// Writes `t` as a Snapshot taken at `taken_at`, without copying it first.
    pub fn write_tree(t: &Tree, taken_at: u64, mut w: impl Write) -> Result<(), SnapshotError> {
        w.write_all(MAGIC)?;
        w.write_all(&VERSION.to_le_bytes())?;
        w.write_all(&[0, 0])?;

        let mut z = zstd::Encoder::new(w, 3)?;
        z.include_checksum(true)?;
        z.write_all(&taken_at.to_le_bytes())?;
        write_str(&mut z, &t.volume)?;
        z.write_all(&(t.len() as u32).to_le_bytes())?;
        write_str(&mut z, &t.names)?;
        write_u32s(&mut z, &t.name_len)?;
        let kinds: Vec<u8> = t
            .kind
            .iter()
            .zip(&t.flags)
            .map(|(k, f)| {
                f | if *k == EntryKind::Folder {
                    FOLDER_BIT
                } else {
                    0
                }
            })
            .collect();
        z.write_all(&kinds)?;
        write_u32s(&mut z, &t.parent)?;
        write_u64s(&mut z, &t.logical)?;
        write_u64s(&mut z, &t.on_disk)?;
        write_u64s(&mut z, &t.files)?;
        z.write_all(&(t.hardlink_primary.len() as u32).to_le_bytes())?;
        for &(other, primary) in &t.hardlink_primary {
            z.write_all(&other.to_le_bytes())?;
            z.write_all(&primary.to_le_bytes())?;
        }
        z.write_all(&(t.exact_names.len() as u32).to_le_bytes())?;
        let mut order = Vec::with_capacity(t.len().saturating_sub(1));
        for p in 0..t.len() {
            let mut c = t.first_child[p];
            while c != NONE {
                order.push(c);
                c = t.next_sibling[c as usize];
            }
        }
        for (id, units) in &t.exact_names {
            z.write_all(&id.to_le_bytes())?;
            z.write_all(&(units.len() as u32).to_le_bytes())?;
            for u in units {
                z.write_all(&u.to_le_bytes())?;
            }
        }
        write_u32s(&mut z, &order)?;
        write_u32s(&mut z, &t.modified)?;
        z.write_all(&(t.link_ids.len() as u32).to_le_bytes())?;
        for &(primary, identity) in &t.link_ids {
            z.write_all(&primary.to_le_bytes())?;
            z.write_all(&identity.to_le_bytes())?;
        }
        z.finish()?.flush()?;
        Ok(())
    }

    pub fn read_from(mut r: impl Read) -> Result<Snapshot, SnapshotError> {
        let mut header = [0u8; 12];
        r.read_exact(&mut header)
            .map_err(|_| SnapshotError::NotASnapshot)?;
        if &header[..8] != MAGIC {
            return Err(SnapshotError::NotASnapshot);
        }
        let version = u16::from_le_bytes([header[8], header[9]]);
        if version == 0 || version > VERSION {
            return Err(SnapshotError::UnsupportedVersion(version));
        }

        let read = std::rc::Rc::new(std::cell::Cell::new(0u64));
        let counted = Counted {
            inner: r,
            read: read.clone(),
        };
        let mut decoder = zstd::Decoder::new(counted)?;
        let mut body = Vec::new();
        let mut chunk = vec![0u8; 1 << 16];
        loop {
            let got = decoder
                .read(&mut chunk)
                .map_err(|_| SnapshotError::Corrupt("compressed data is invalid"))?;
            if got == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..got]);
            let limit = MAX_BODY.min(
                read.get()
                    .saturating_mul(MAX_RATIO)
                    .saturating_add(BODY_FLOOR),
            );
            if body.len() as u64 > limit {
                return Err(SnapshotError::Corrupt(
                    "far more data than the file can hold",
                ));
            }
        }
        decode_body(&body, version)
    }
}

fn decode_body(body: &[u8], version: u16) -> Result<Snapshot, SnapshotError> {
    let mut c = Cursor(body);
    let taken_at = c.u64()?;
    let volume = c.string()?;
    let n = c.u32()? as usize;
    if n == 0 || n >= NONE as usize {
        return Err(SnapshotError::Corrupt("entry count"));
    }
    let names = c.string()?;
    let name_len = c.u32s(n)?;
    let kinds = c.take(n)?;
    let parent = c.u32s(n)?;
    let logical = c.u64s(n)?;
    let on_disk = c.u64s(n)?;
    let files = c.u64s(n)?;
    let m = c.u32()? as usize;
    let mut hardlink_primary = Vec::with_capacity(m.min(n));
    for _ in 0..m {
        hardlink_primary.push((c.u32()?, c.u32()?));
    }
    let mut exact_names = Vec::new();
    if version >= 2 {
        let k = c.u32()? as usize;
        for _ in 0..k {
            let id = c.u32()?;
            let len = c.u32()? as usize;
            let bytes = c.take(
                len.checked_mul(2)
                    .ok_or(SnapshotError::Corrupt("exact name length"))?,
            )?;
            let units = bytes
                .as_chunks()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b))
                .collect();
            exact_names.push((id, units));
        }
    }
    let order = if version >= 3 {
        Some(c.u32s(n - 1)?)
    } else {
        None
    };
    let modified = if version >= 5 { Some(c.u32s(n)?) } else { None };
    let mut link_ids = Vec::new();
    if version >= 6 {
        for _ in 0..c.u32()? {
            link_ids.push((c.u32()?, c.u64()?));
        }
    }
    if !c.0.is_empty() {
        return Err(SnapshotError::Corrupt("trailing data"));
    }

    let flag_mask = if version >= 4 {
        CLOUD | UNREADABLE | INCOMPLETE
    } else {
        CLOUD
    };
    let mut tree = Tree::with_capacity(volume, n);
    tree.names = names;
    let mut start = 0usize;
    for (i, &len) in name_len.iter().enumerate() {
        let end = start
            .checked_add(len as usize)
            .ok_or(SnapshotError::Corrupt("name length"))?;
        if tree.names.get(start..end).is_none() {
            return Err(SnapshotError::Corrupt("name bounds"));
        }
        let p = parent[i];
        if (i == 0) != (p == NONE) || (p != NONE && p as usize >= n) || p as usize == i {
            return Err(SnapshotError::Corrupt("parent reference"));
        }
        tree.name_start.push(start as u32);
        tree.name_len.push(len);
        tree.kind.push(if kinds[i] & FOLDER_BIT != 0 {
            EntryKind::Folder
        } else {
            EntryKind::File
        });
        tree.flags.push(kinds[i] & flag_mask);
        tree.parent.push(NONE);
        tree.first_child.push(NONE);
        tree.next_sibling.push(NONE);
        start = end;
    }
    if start != tree.names.len() {
        return Err(SnapshotError::Corrupt("name table size"));
    }
    tree.logical = logical;
    tree.on_disk = on_disk;
    tree.files = files;
    tree.modified = modified.unwrap_or_else(|| vec![0; n]);

    match &order {
        Some(order) => link_in_order(&mut tree, &parent, order)?,
        None => {
            for (i, &p) in parent.iter().enumerate().skip(1) {
                tree.link(i as u32, p);
            }
        }
    }
    let mut seen = vec![false; n];
    tree.mark_reachable(0, &mut seen);
    if seen.iter().any(|s| !s) {
        return Err(SnapshotError::Corrupt("entries not connected to the root"));
    }
    check_sizes(&tree)?;
    let sorted = hardlink_primary.windows(2).all(|w| w[0].0 < w[1].0);
    let in_range = hardlink_primary
        .iter()
        .all(|&(o, p)| (o as usize) < n && (p as usize) < n);
    if !sorted || !in_range {
        return Err(SnapshotError::Corrupt("hardlink table"));
    }
    tree.hardlink_primary = hardlink_primary;
    if !link_ids.windows(2).all(|w| w[0].0 < w[1].0)
        || link_ids.iter().any(|&(p, _)| p as usize >= n)
    {
        return Err(SnapshotError::Corrupt("hardlink identities"));
    }
    tree.link_ids = link_ids;
    if !exact_names.windows(2).all(|w| w[0].0 < w[1].0)
        || exact_names.iter().any(|&(id, _)| id as usize >= n)
    {
        return Err(SnapshotError::Corrupt("exact name table"));
    }
    tree.exact_names = exact_names;
    if order.is_none() {
        tree.sort_children();
    }
    Ok(Snapshot { taken_at, tree })
}

/// Files have no children, and no folder's children add up to more than the folder
/// (in either size or in file count), so sums over children never overflow.
fn check_sizes(tree: &Tree) -> Result<(), SnapshotError> {
    for p in 0..tree.len() {
        let mut c = tree.first_child[p];
        if c != NONE && tree.kind[p] == EntryKind::File {
            return Err(SnapshotError::Corrupt("a file has children"));
        }
        let (mut logical, mut on_disk, mut files) = (0u64, 0u64, 0u64);
        while c != NONE {
            let ci = c as usize;
            let too_big = || SnapshotError::Corrupt("a folder is smaller than its contents");
            logical = logical.checked_add(tree.logical[ci]).ok_or_else(too_big)?;
            on_disk = on_disk.checked_add(tree.on_disk[ci]).ok_or_else(too_big)?;
            files = files.checked_add(tree.files[ci]).ok_or_else(too_big)?;
            c = tree.next_sibling[ci];
        }
        if logical > tree.logical[p] || on_disk > tree.on_disk[p] || files > tree.files[p] {
            return Err(SnapshotError::Corrupt(
                "a folder is smaller than its contents",
            ));
        }
    }
    Ok(())
}

/// Counts the compressed bytes read, for the decompression ratio limit.
struct Counted<R> {
    inner: R,
    read: std::rc::Rc<std::cell::Cell<u64>>,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

/// Rebuilds the child lists from the stored order: no sorting, one pass. Each
/// Entry must appear once, grouped under its own parent, parents ascending.
fn link_in_order(tree: &mut Tree, parent: &[u32], order: &[u32]) -> Result<(), SnapshotError> {
    let bad = || SnapshotError::Corrupt("child order");
    let mut placed = vec![false; parent.len()];
    let (mut group, mut last) = (NONE, NONE);
    for &c in order {
        let ci = c as usize;
        if c == 0 || ci >= parent.len() || placed[ci] {
            return Err(bad());
        }
        placed[ci] = true;
        let p = parent[ci];
        tree.parent[ci] = p;
        if p != group {
            if group != NONE && p < group {
                return Err(bad());
            }
            group = p;
            tree.first_child[p as usize] = c;
        } else {
            tree.next_sibling[last as usize] = c;
        }
        last = c;
    }
    Ok(())
}

fn write_str(w: &mut impl Write, s: &str) -> std::io::Result<()> {
    w.write_all(&(s.len() as u32).to_le_bytes())?;
    w.write_all(s.as_bytes())
}

fn write_u32s(w: &mut impl Write, v: &[u32]) -> std::io::Result<()> {
    let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    w.write_all(&bytes)
}

fn write_u64s(w: &mut impl Write, v: &[u64]) -> std::io::Result<()> {
    let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    w.write_all(&bytes)
}

/// Bounds-checked reader over the decompressed body. Every length is checked
/// against the bytes actually present before anything is allocated.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], SnapshotError> {
        if n > self.0.len() {
            return Err(SnapshotError::Corrupt("unexpected end of data"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u32(&mut self) -> Result<u32, SnapshotError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, SnapshotError> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_le_bytes(a))
    }

    fn string(&mut self) -> Result<String, SnapshotError> {
        let len = self.u32()? as usize;
        let b = self.take(len)?;
        String::from_utf8(b.to_vec()).map_err(|_| SnapshotError::Corrupt("text is not UTF-8"))
    }

    fn u32s(&mut self, n: usize) -> Result<Vec<u32>, SnapshotError> {
        let b = self.take(
            n.checked_mul(4)
                .ok_or(SnapshotError::Corrupt("column size"))?,
        )?;
        let (numbers, _) = b.as_chunks();
        Ok(numbers.iter().map(|c| u32::from_le_bytes(*c)).collect())
    }

    fn u64s(&mut self, n: usize) -> Result<Vec<u64>, SnapshotError> {
        let b = self.take(
            n.checked_mul(8)
                .ok_or(SnapshotError::Corrupt("column size"))?,
        )?;
        let (numbers, _) = b.as_chunks();
        Ok(numbers.iter().map(|c| u64::from_le_bytes(*c)).collect())
    }
}
