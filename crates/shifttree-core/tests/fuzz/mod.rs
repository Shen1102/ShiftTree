//! Shared Snapshot fuzzing (feature 3.2): seed Snapshots, body mutations, and the
//! checks every loaded Tree must pass. Used by `tests/snapshot_fuzz.rs` (and by the
//! treemap crate's test, which also runs the views over each loaded Tree).
#![allow(dead_code)]

use std::io::Read;

use shifttree_core::{EntryKind, RawEntry, SizeKind, Snapshot, SnapshotError, Tree, TreeBuilder};

pub const HEADER: usize = 12;

/// xorshift64*: small, fast, and the same on every machine for a given seed.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

fn file(key: u64, parent: u64, name: &str, size: u64) -> RawEntry {
    RawEntry {
        key,
        parent,
        name: name.into(),
        kind: EntryKind::File,
        on_disk: size,
        logical: size / 2 + 1,
        ..RawEntry::default()
    }
}

fn folder(key: u64, parent: u64, name: &str) -> RawEntry {
    RawEntry {
        key,
        parent,
        name: name.into(),
        kind: EntryKind::Folder,
        ..RawEntry::default()
    }
}

/// Trees of several shapes: nested folders, Hardlinks, an exact UTF-16 name, a Cloud
/// Placeholder, an Unreadable folder, `<Unknown>` space, and a one-entry tree.
pub fn seed_trees() -> Vec<Tree> {
    let mut out = Vec::new();

    let mut b = TreeBuilder::new("T:", 1);
    b.push(folder(2, 1, "games"));
    b.push(file(3, 2, "a.pak", 4000));
    b.push(file(4, 2, "b.pak", 2000));
    b.push(folder(5, 2, "saves"));
    b.push(file(6, 5, "c.sav", 100));
    b.push(folder(7, 1, "docs"));
    b.push(file(8, 7, "e.pdf", 1500));
    b.push(RawEntry {
        hardlink: Some(99),
        ..file(9, 7, "link1.dll", 800)
    });
    b.push(RawEntry {
        hardlink: Some(99),
        ..file(10, 2, "link2.dll", 800)
    });
    b.push(RawEntry {
        exact_name: Some(vec![0x66, 0xD800, 0x67]),
        ..file(11, 1, "f\u{FFFD}g", 64)
    });
    b.push(RawEntry {
        cloud_placeholder: true,
        ..file(12, 7, "cloud.docx", 0)
    });
    b.push(folder(13, 1, "locked"));
    b.mark_unreadable(13);
    if let Ok(mut t) = b.finish() {
        let used = t.size(t.root(), SizeKind::OnDisk) + 5000;
        t.add_unknown(used);
        out.push(t);
    }

    let mut b = TreeBuilder::new("D:", 1);
    for i in 0..40u64 {
        let f = 100 + i;
        b.push(folder(f, 1, &format!("dir{i}")));
        for j in 0..5u64 {
            b.push(file(
                1000 + i * 10 + j,
                f,
                &format!("f{j}.bin"),
                (i + 1) * (j + 3) * 4096,
            ));
        }
    }
    if let Ok(t) = b.finish() {
        out.push(t);
    }

    if let Ok(t) = TreeBuilder::new("E:", 1).finish() {
        out.push(t);
    }
    out
}

/// A Snapshot file's uncompressed body, and its version.
pub fn body_of(file: &[u8]) -> (Vec<u8>, u16) {
    let version = u16::from_le_bytes([file[8], file[9]]);
    let mut body = Vec::new();
    zstd::Decoder::new(&file[HEADER..])
        .and_then(|mut d| d.read_to_end(&mut body))
        .unwrap_or_else(|e| unreachable!("seed does not decompress: {e}"));
    (body, version)
}

/// Wraps a body as a Snapshot file of the given version.
pub fn file_of(body: &[u8], version: u16) -> Vec<u8> {
    let mut out = b"SHFTSNAP".to_vec();
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    let mut z = zstd::Encoder::new(out, 1).unwrap_or_else(|e| unreachable!("{e}"));
    z.include_checksum(true)
        .unwrap_or_else(|e| unreachable!("{e}"));
    std::io::Write::write_all(&mut z, body).unwrap_or_else(|e| unreachable!("{e}"));
    z.finish().unwrap_or_else(|e| unreachable!("{e}"))
}

/// A Tree as the body of a version 6 file, the last with plain columns.
pub fn old_body(t: &Tree, taken_at: u64) -> Vec<u8> {
    let entries: Vec<_> = (0..t.len() as u32).filter_map(|i| t.entry(i)).collect();
    let mut b = taken_at.to_le_bytes().to_vec();
    let u32_to = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let text = |b: &mut Vec<u8>, s: &str| {
        u32_to(b, s.len() as u32);
        b.extend_from_slice(s.as_bytes());
    };
    text(&mut b, t.volume());
    u32_to(&mut b, t.len() as u32);
    let names: String = entries.iter().map(|&e| t.name(e)).collect();
    text(&mut b, &names);
    for &e in &entries {
        u32_to(&mut b, t.name(e).len() as u32);
    }
    for &e in &entries {
        let folder = t.kind(e) == EntryKind::Folder;
        b.push(
            u8::from(folder) << 7
                | u8::from(t.is_cloud_placeholder(e))
                | u8::from(t.is_unreadable(e)) << 1
                | u8::from(t.is_incomplete(e)) << 2,
        );
    }
    for &e in &entries {
        u32_to(&mut b, t.parent(e).map_or(u32::MAX, |p| p.index()));
    }
    for by in [SizeKind::Logical, SizeKind::OnDisk] {
        for &e in &entries {
            b.extend_from_slice(&t.size(e, by).to_le_bytes());
        }
    }
    for &e in &entries {
        b.extend_from_slice(&t.file_count(e).to_le_bytes());
    }
    let links: Vec<_> = entries
        .iter()
        .filter_map(|&e| Some((e.index(), t.hardlink_primary(e)?.index())))
        .collect();
    u32_to(&mut b, links.len() as u32);
    for (other, primary) in links {
        u32_to(&mut b, other);
        u32_to(&mut b, primary);
    }
    let exact: Vec<(u32, Vec<u16>)> = entries
        .iter()
        .filter(|&&e| t.os_name(e) != t.name(e))
        .map(|&e| (e.index(), units(&t.os_name(e))))
        .collect();
    u32_to(&mut b, exact.len() as u32);
    for (id, units) in exact {
        u32_to(&mut b, id);
        u32_to(&mut b, units.len() as u32);
        for u in units {
            b.extend_from_slice(&u.to_le_bytes());
        }
    }
    for c in entries.iter().flat_map(|&e| t.children(e)) {
        u32_to(&mut b, c.index());
    }
    for &e in &entries {
        u32_to(&mut b, t.modified(e).unwrap_or(0));
    }
    let ids: Vec<_> = entries
        .iter()
        .filter(|&&e| t.hardlink_primary(e).is_none())
        .filter_map(|&e| Some((e.index(), t.hardlink_identity(e)?)))
        .collect();
    u32_to(&mut b, ids.len() as u32);
    for (primary, id) in ids {
        u32_to(&mut b, primary);
        b.extend_from_slice(&id.to_le_bytes());
    }
    b
}

#[cfg(windows)]
fn units(name: &std::ffi::OsStr) -> Vec<u16> {
    std::os::windows::ffi::OsStrExt::encode_wide(name).collect()
}
#[cfg(not(windows))]
fn units(name: &std::ffi::OsStr) -> Vec<u16> {
    name.to_string_lossy().encode_utf16().collect()
}

/// Seed Snapshot files: every seed tree in the current format, then in older ones
/// (6 to 3 with fewer and fewer tables, 2 without the child order, 1 also without
/// exact names) where the tree allows.
pub fn seed_files() -> Vec<(Vec<u8>, Tree)> {
    let mut out = Vec::new();
    for t in seed_trees() {
        let mut file = Vec::new();
        Snapshot {
            taken_at: 1_700_000_000,
            tree: t.clone(),
        }
        .write_to(&mut file)
        .unwrap_or_else(|e| unreachable!("{e}"));
        let body = old_body(&t, 1_700_000_000);
        let n = t.len();
        out.push((file, t.clone()));
        out.push((file_of(&body, 6), t.clone()));
        // Version 5 has no hardlink identities.
        let links = t.hardlink_identities().count();
        let v5 = &body[..body.len() - 4 - 12 * links];
        out.push((file_of(v5, 5), t.clone()));
        // Version 4 and 3 have no modified times (the seeds have none to lose).
        let v4 = &v5[..v5.len() - 4 * n];
        out.push((file_of(v4, 4), t.clone()));
        out.push((file_of(v4, 3), t.clone()));
        let order = 4 * (n - 1);
        let v2 = &v4[..v4.len() - order];
        out.push((file_of(v2, 2), t.clone()));
        // Version 1 has no exact-name table: only when it is empty (its count is 0).
        if v2.len() >= 4 && v2[v2.len() - 4..] == [0, 0, 0, 0] {
            out.push((file_of(&v2[..v2.len() - 4], 1), t.clone()));
        }
    }
    out
}

const INTERESTING: [u32; 8] = [0, 1, 2, 0x7F, 0xFFFF, 0x7FFF_FFFF, 0xFFFF_FFFE, 0xFFFF_FFFF];

/// Damages a body in one to four random ways.
pub fn mutate(body: &mut Vec<u8>, rng: &mut Rng) {
    for _ in 0..1 + rng.below(4) {
        let len = body.len().max(1);
        match rng.below(9) {
            0 => {
                let i = rng.below(len);
                if let Some(b) = body.get_mut(i) {
                    *b ^= 1 << rng.below(8);
                }
            }
            1 => {
                let i = rng.below(len);
                if let Some(b) = body.get_mut(i) {
                    *b = rng.next() as u8;
                }
            }
            2 | 3 => {
                // A planted count or length: small, boundary, or near another entry's id.
                let i = rng.below(len);
                let v = if rng.below(2) == 0 {
                    INTERESTING[rng.below(INTERESTING.len())]
                } else {
                    rng.below(64) as u32
                };
                for (k, byte) in v.to_le_bytes().iter().enumerate() {
                    if let Some(b) = body.get_mut(i + k) {
                        *b = *byte;
                    }
                }
            }
            4 => body.truncate(rng.below(len)),
            5 => {
                let i = rng.below(len + 1).min(body.len());
                let extra: Vec<u8> = (0..1 + rng.below(16)).map(|_| rng.next() as u8).collect();
                body.splice(i..i, extra);
            }
            6 => {
                let i = rng.below(len).min(body.len());
                let j = (i + 1 + rng.below(16)).min(body.len());
                body.drain(i..j);
            }
            7 => {
                // Swap two u32-sized pieces (e.g. two parent ids).
                if body.len() >= 8 {
                    let i = rng.below(body.len() - 4);
                    let j = rng.below(body.len() - 4);
                    for k in 0..4 {
                        body.swap(i + k, j + k);
                    }
                }
            }
            _ => {
                let i = rng.below(len).min(body.len());
                let j = (i + 1 + rng.below(32)).min(body.len());
                let piece = body[i..j].to_vec();
                body.splice(j..j, piece);
            }
        }
    }
}

/// Everything the rest of the app relies on in a Tree. Returns what is wrong.
pub fn check_tree(t: &Tree) -> Result<(), String> {
    let n = t.len();
    if n == 0 {
        return Err("empty tree".into());
    }
    let root = t.root();
    if t.parent(root).is_some() {
        return Err("root has a parent".into());
    }
    let mut seen = vec![false; n];
    let mut stack = vec![root];
    let mut visited = 0usize;
    while let Some(id) = stack.pop() {
        let i = id.index() as usize;
        if std::mem::replace(&mut seen[i], true) {
            return Err(format!("entry {i} is reached twice"));
        }
        visited += 1;
        let (mut on_disk, mut logical, mut files, mut kids) = (0u64, 0u64, 0u64, 0usize);
        for c in t.children(id) {
            kids += 1;
            if kids > n {
                return Err(format!("entry {i} has a looping child list"));
            }
            if t.parent(c) != Some(id) {
                return Err(format!("child {} of {i} names another parent", c.index()));
            }
            on_disk = on_disk
                .checked_add(t.size(c, SizeKind::OnDisk))
                .ok_or("child sizes overflow")?;
            logical = logical
                .checked_add(t.size(c, SizeKind::Logical))
                .ok_or("child sizes overflow")?;
            files = files
                .checked_add(t.file_count(c))
                .ok_or("child file counts overflow")?;
            stack.push(c);
        }
        if kids > 0 && t.kind(id) == EntryKind::File {
            return Err(format!("file {i} has children"));
        }
        if on_disk > t.size(id, SizeKind::OnDisk) || logical > t.size(id, SizeKind::Logical) {
            return Err(format!("children of {i} are bigger than it"));
        }
        if files > t.file_count(id) {
            return Err(format!("children of {i} hold more files than it"));
        }
    }
    if visited != n {
        return Err(format!(
            "{} entries are not reachable from the root",
            n - visited
        ));
    }
    for i in 0..n as u32 {
        let id = t.entry(i).ok_or("entry index out of range")?;
        let _ = t.path(id);
        let _ = t.os_path(id);
        if let Some(p) = t.hardlink_primary(id)
            && p.index() as usize >= n
        {
            return Err(format!("hardlink of {i} points outside the tree"));
        }
    }
    Ok(())
}

/// Loads a (possibly damaged) Snapshot file and checks the result. Errors are fine;
/// panics are caught and reported, as are Trees that fail [`check_tree`].
pub fn load_and_check(file: &[u8]) -> Result<Option<Tree>, String> {
    let started = std::time::Instant::now();
    let loaded = std::panic::catch_unwind(|| Snapshot::read_from(file));
    let elapsed = started.elapsed();
    if elapsed > std::time::Duration::from_secs(1) {
        return Err(format!("loading took {elapsed:?}"));
    }
    match loaded {
        Err(p) => Err(format!(
            "panicked: {}",
            p.downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_default()
        )),
        Ok(Err(SnapshotError::Io(e))) => Err(format!("unexpected I/O error: {e}")),
        Ok(Err(_)) => Ok(None),
        Ok(Ok(s)) => check_tree(&s.tree).map(|()| Some(s.tree)),
    }
}
