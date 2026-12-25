//! Snapshot: a saved, timestamped Tree. See docs/adr/0006.
//!
//! File layout:
//! ```text
//! "SHFTSNAP"  8 bytes magic
//! version     u16 LE
//! reserved    u16 (zero)
//! body        one zstd frame (with checksum) holding the columns below, little-endian
//! ```
//! Body, version 7. `var` is a LEB128 varint, `zig` one of a signed difference
//! (zigzag, wrapping). What can be worked out from other columns is stored as the
//! difference from that, which is nearly always 0:
//! taken_at u64 · volume (u32 len + utf8) · n u32 · kind/flags u8×n
//! · name_len var×n · names (u32 len + utf8)
//! · parent zig×n, from the Entry before (the root's is -1)
//! · child order zig×(n-1), from the one before: every non-root Entry, grouped by
//!   parent (ascending), each group in display order
//! · logical var×n and files var×n, less what the children add up to
//! · on_disk zig×n: a folder's from what its children add up to, a file's from its
//!   logical size in whole [`CLUSTER`]s
//! · modified u32×n (Unix seconds, 0 unknown; a folder's is the newest inside it)
//! · hardlink pairs (u32 m + (entry var from the one before, primary zig from entry)×m)
//! · exact names (u32 k + (u32 entry, u32 units, u16×units)×k)
//! · hardlink identities (u32 m + primary var×m, from the one before + identity u64×m)
//!
//! Body, versions 1 to 6: taken_at u64 · volume · n u32 · names (u32 len + utf8)
//! · name_len u32×n · kind/flags u8×n · parent u32×n · logical u64×n · on_disk u64×n
//! · files u64×n · hardlink pairs (u32 m + (u32, u32)×m)
//! · exact names, version 2 and later
//! · child order u32×(n-1), version 3 and later; older versions re-sort on load
//! · modified u32×n, version 5 and later; older versions load as unknown
//! · hardlink identities (u32 m + (u32 primary, u64 identity)×m), version 6
//!
//! kind/flags: 0x80 folder · 0x01 Cloud Placeholder · 0x02 Unreadable and 0x04
//! Incomplete (version 4 and later; earlier versions never set them)

use std::io::{Read, Write};

use crate::tree::{CLOUD, EntryKind, INCOMPLETE, NONE, Tree, UNREADABLE};

const MAGIC: &[u8; 8] = b"SHFTSNAP";
const VERSION: u16 = 7;
/// The usual cluster of NTFS: what a file's size on disk is guessed from.
const CLUSTER: u64 = 4096;
const FOLDER_BIT: u8 = 0x80;
/// How far back repeats are looked for: 32 MB, which reading also needs in memory.
const WINDOW_LOG: u32 = 25;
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
        // The same names come again megabytes apart.
        z.long_distance_matching(true)?;
        z.window_log(WINDOW_LOG)?;
        z.write_all(&taken_at.to_le_bytes())?;
        write_str(&mut z, &t.volume)?;
        z.write_all(&(t.len() as u32).to_le_bytes())?;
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
        write_vars(&mut z, t.name_len.iter().map(|&l| l.into()))?;
        write_str(&mut z, &t.names)?;
        // The root's is NONE, which reads as -1.
        write_steps(&mut z, t.parent.iter().map(|&p| i64::from(p as i32)))?;
        let order = (0..t.len()).flat_map(|p| {
            let next = |&c: &u32| Some(t.next_sibling[c as usize]).filter(|&c| c != NONE);
            std::iter::successors(Some(t.first_child[p]).filter(|&c| c != NONE), next)
        });
        write_steps(&mut z, order.map(i64::from))?;

        let children = |column: &[u64]| {
            let mut sums = vec![0u64; t.len()];
            for (&p, &v) in t.parent.iter().zip(column).skip(1) {
                let sum = &mut sums[p as usize];
                *sum = sum.wrapping_add(v);
            }
            sums
        };
        for column in [&t.logical, &t.files] {
            let sums = children(column);
            write_vars(
                &mut z,
                column.iter().zip(sums).map(|(v, s)| v.wrapping_sub(s)),
            )?;
        }
        let sums = children(&t.on_disk);
        let off = (0..t.len()).map(|i| {
            let guess = match t.kind[i] {
                EntryKind::Folder => sums[i],
                EntryKind::File => whole_clusters(t.logical[i]),
            };
            zigzag(t.on_disk[i].wrapping_sub(guess) as i64)
        });
        write_vars(&mut z, off)?;
        drop(sums);
        write_u32s(&mut z, &t.modified)?;

        z.write_all(&(t.hardlink_primary.len() as u32).to_le_bytes())?;
        let mut last = 0;
        let pairs = t.hardlink_primary.iter().flat_map(|&(other, primary)| {
            let step = u64::from(other - last);
            last = other;
            [step, zigzag(i64::from(primary) - i64::from(other))]
        });
        write_vars(&mut z, pairs)?;
        z.write_all(&(t.exact_names.len() as u32).to_le_bytes())?;
        for (id, units) in &t.exact_names {
            z.write_all(&id.to_le_bytes())?;
            z.write_all(&(units.len() as u32).to_le_bytes())?;
            for u in units {
                z.write_all(&u.to_le_bytes())?;
            }
        }
        z.write_all(&(t.link_ids.len() as u32).to_le_bytes())?;
        let mut last = 0;
        let steps = t.link_ids.iter().map(|&(primary, _)| {
            let step = u64::from(primary - last);
            last = primary;
            step
        });
        write_vars(&mut z, steps)?;
        for &(_, identity) in &t.link_ids {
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

/// A body's columns as read, not yet checked against each other.
#[derive(Default)]
struct Columns {
    taken_at: u64,
    volume: String,
    names: String,
    name_len: Vec<u32>,
    kinds: Vec<u8>,
    parent: Vec<u32>,
    logical: Vec<u64>,
    on_disk: Vec<u64>,
    files: Vec<u64>,
    hardlink_primary: Vec<(u32, u32)>,
    exact_names: Vec<(u32, Vec<u16>)>,
    /// None: children are to be sorted.
    order: Option<Vec<u32>>,
    modified: Vec<u32>,
    link_ids: Vec<(u32, u64)>,
}

impl Columns {
    fn read(body: &[u8], version: u16) -> Result<Self, SnapshotError> {
        let mut c = Cursor(body);
        let mut out = Columns {
            taken_at: c.u64()?,
            volume: c.string()?,
            ..Self::default()
        };
        let n = c.u32()? as usize;
        if n == 0 || n >= NONE as usize {
            return Err(SnapshotError::Corrupt("entry count"));
        }
        if version >= 7 {
            out.compact(&mut c, n)?;
        } else {
            out.plain(&mut c, n, version)?;
        }
        if !c.0.is_empty() {
            return Err(SnapshotError::Corrupt("trailing data"));
        }
        Ok(out)
    }

    /// Versions 1 to 6.
    fn plain(&mut self, c: &mut Cursor, n: usize, version: u16) -> Result<(), SnapshotError> {
        self.names = c.string()?;
        self.name_len = c.u32s(n)?;
        self.kinds = c.take(n)?.to_vec();
        self.parent = c.u32s(n)?;
        self.logical = c.u64s(n)?;
        self.on_disk = c.u64s(n)?;
        self.files = c.u64s(n)?;
        for _ in 0..c.u32()? {
            self.hardlink_primary.push((c.u32()?, c.u32()?));
        }
        if version >= 2 {
            self.exact_names = c.exact_names()?;
        }
        if version >= 3 {
            self.order = Some(c.u32s(n - 1)?);
        }
        self.modified = if version >= 5 { c.u32s(n)? } else { vec![0; n] };
        if version >= 6 {
            for _ in 0..c.u32()? {
                self.link_ids.push((c.u32()?, c.u64()?));
            }
        }
        Ok(())
    }

    /// Version 7. The sizes and file counts are still differences: see [`add_up`].
    fn compact(&mut self, c: &mut Cursor, n: usize) -> Result<(), SnapshotError> {
        // First, so that `n` is known to fit the file before anything is allocated.
        self.kinds = c.take(n)?.to_vec();
        self.name_len = (0..n).map(|_| c.var_u32()).collect::<Result<_, _>>()?;
        self.names = c.string()?;
        self.parent = c.steps(n)?;
        self.order = Some(c.steps(n - 1)?);
        self.logical = c.vars(n)?;
        self.files = c.vars(n)?;
        self.on_disk = c.vars(n)?;
        for d in &mut self.on_disk {
            *d = unzigzag(*d) as u64;
        }
        self.modified = c.u32s(n)?;
        let bad = || SnapshotError::Corrupt("hardlink table");
        let mut last = 0u32;
        for _ in 0..c.u32()? {
            last = last.checked_add(c.var_u32()?).ok_or_else(bad)?;
            let primary = i64::from(last).checked_add(unzigzag(c.var()?));
            let primary = primary
                .and_then(|p| u32::try_from(p).ok())
                .ok_or_else(bad)?;
            self.hardlink_primary.push((last, primary));
        }
        self.exact_names = c.exact_names()?;
        let m = c.u32()?;
        let mut last = 0u32;
        for _ in 0..m {
            last = last.checked_add(c.var_u32()?).ok_or_else(bad)?;
            self.link_ids.push((last, 0));
        }
        for (_, identity) in &mut self.link_ids {
            *identity = c.u64()?;
        }
        Ok(())
    }
}

/// A file's size in whole clusters.
fn whole_clusters(logical: u64) -> u64 {
    logical.wrapping_add(CLUSTER - 1) & !(CLUSTER - 1)
}

/// Turns the differences of version 7 into sizes and file counts. `down` has every
/// Entry after its parent. Wrong values wrap, and [`check_sizes`] then refuses them.
fn add_up(tree: &mut Tree, down: &[u32]) {
    for &e in down.iter().rev() {
        let i = e as usize;
        if tree.kind[i] == EntryKind::File {
            tree.on_disk[i] = tree.on_disk[i].wrapping_add(whole_clusters(tree.logical[i]));
        }
        let p = tree.parent[i];
        if p != NONE {
            let p = p as usize;
            tree.logical[p] = tree.logical[p].wrapping_add(tree.logical[i]);
            tree.on_disk[p] = tree.on_disk[p].wrapping_add(tree.on_disk[i]);
            tree.files[p] = tree.files[p].wrapping_add(tree.files[i]);
        }
    }
}

fn decode_body(body: &[u8], version: u16) -> Result<Snapshot, SnapshotError> {
    let Columns {
        taken_at,
        volume,
        names,
        name_len,
        kinds,
        parent,
        logical,
        on_disk,
        files,
        hardlink_primary,
        exact_names,
        order,
        modified,
        link_ids,
    } = Columns::read(body, version)?;
    let n = kinds.len();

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
    tree.modified = modified;

    match &order {
        Some(order) => link_in_order(&mut tree, &parent, order)?,
        None => {
            for (i, &p) in parent.iter().enumerate().skip(1) {
                tree.link(i as u32, p);
            }
        }
    }
    // Every Entry was linked once, so this ends; one in a loop is never reached.
    let mut down: Vec<u32> = Vec::with_capacity(n);
    down.push(0);
    let mut at = 0;
    while let Some(&e) = down.get(at) {
        let mut c = tree.first_child[e as usize];
        while c != NONE {
            down.push(c);
            c = tree.next_sibling[c as usize];
        }
        at += 1;
    }
    if down.len() != n {
        return Err(SnapshotError::Corrupt("entries not connected to the root"));
    }
    if version >= 7 {
        add_up(&mut tree, &down);
    }
    drop(down);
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

fn write_vars(w: &mut impl Write, v: impl Iterator<Item = u64>) -> std::io::Result<()> {
    let mut bytes = Vec::with_capacity(1 << 16);
    for mut x in v {
        while x >= 0x80 {
            bytes.push(x as u8 | 0x80);
            x >>= 7;
        }
        bytes.push(x as u8);
        if bytes.len() > (1 << 16) - 16 {
            w.write_all(&bytes)?;
            bytes.clear();
        }
    }
    w.write_all(&bytes)
}

/// Each number as its difference from the one before, the first from 0.
fn write_steps(w: &mut impl Write, v: impl Iterator<Item = i64>) -> std::io::Result<()> {
    let mut last = 0;
    write_vars(w, v.map(|x| zigzag(x - std::mem::replace(&mut last, x))))
}

/// Small numbers of either sign become small numbers: 0, -1, 1, -2 → 0, 1, 2, 3.
fn zigzag(x: i64) -> u64 {
    ((x << 1) ^ (x >> 63)) as u64
}

fn unzigzag(x: u64) -> i64 {
    (x >> 1) as i64 ^ -((x & 1) as i64)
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

    fn var(&mut self) -> Result<u64, SnapshotError> {
        let mut out = 0u64;
        for (i, &b) in self.0.iter().take(10).enumerate() {
            out |= u64::from(b & 0x7F) << (7 * i);
            if b < 0x80 {
                self.0 = &self.0[i + 1..];
                return Ok(out);
            }
        }
        Err(SnapshotError::Corrupt("number"))
    }

    fn var_u32(&mut self) -> Result<u32, SnapshotError> {
        u32::try_from(self.var()?).map_err(|_| SnapshotError::Corrupt("number"))
    }

    fn vars(&mut self, n: usize) -> Result<Vec<u64>, SnapshotError> {
        (0..n).map(|_| self.var()).collect()
    }

    /// Entry numbers written by [`write_steps`]; -1 is [`NONE`].
    fn steps(&mut self, n: usize) -> Result<Vec<u32>, SnapshotError> {
        let mut last = 0i64;
        (0..n)
            .map(|_| {
                last = last.wrapping_add(unzigzag(self.var()?));
                match last {
                    -1 => Ok(NONE),
                    _ => u32::try_from(last).map_err(|_| SnapshotError::Corrupt("number")),
                }
            })
            .collect()
    }

    fn exact_names(&mut self) -> Result<Vec<(u32, Vec<u16>)>, SnapshotError> {
        let mut out = Vec::new();
        for _ in 0..self.u32()? {
            let id = self.u32()?;
            let len = (self.u32()? as usize)
                .checked_mul(2)
                .ok_or(SnapshotError::Corrupt("exact name length"))?;
            let (units, _) = self.take(len)?.as_chunks();
            out.push((id, units.iter().map(|b| u16::from_le_bytes(*b)).collect()));
        }
        Ok(out)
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
