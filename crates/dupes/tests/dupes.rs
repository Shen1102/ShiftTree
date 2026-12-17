//! Duplicate finder: same size → quick fingerprint ("probable") → exact hash.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use dupes::{Options, confirm, find, same_size};
use shifttree_core::{EntryId, EntryKind, RawEntry, Tree, TreeBuilder};

const MIB: usize = 1 << 20;

fn sandbox(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("dupes")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap_or_else(|e| unreachable!("{e}"));
    dir
}

/// `len` bytes of a pattern made from `seed`.
fn content(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u32).wrapping_mul(2_654_435_761).to_le_bytes()[1] ^ seed)
        .collect()
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap_or_else(|e| unreachable!("{e}"));
    }
    fs::write(path, bytes).unwrap_or_else(|e| unreachable!("{e}"));
}

fn scan(dir: &Path) -> Tree {
    scan_walk::walk(dir, &scan_walk::WalkOptions::default())
        .unwrap_or_else(|e| unreachable!("{e}"))
        .tree
}

fn names(t: &Tree, ids: &[EntryId]) -> Vec<String> {
    let mut v: Vec<String> = ids.iter().map(|&i| t.name(i).to_owned()).collect();
    v.sort();
    v
}

fn opts() -> Options<'static> {
    static NO: AtomicBool = AtomicBool::new(false);
    Options {
        min_size: MIB as u64,
        cancel: &NO,
    }
}

#[test]
fn only_files_sharing_a_size_are_candidates() {
    let file = |key, name: &str, size, extra: RawEntry| RawEntry {
        key,
        parent: 1,
        name: name.into(),
        kind: EntryKind::File,
        logical: size,
        on_disk: size,
        ..extra
    };
    let mut b = TreeBuilder::new("D:", 1);
    let big = 5 * MIB as u64;
    b.push(file(2, "a.iso", big, RawEntry::default()));
    b.push(file(3, "b.iso", big, RawEntry::default()));
    b.push(file(
        4,
        "online.iso",
        big,
        RawEntry {
            cloud_placeholder: true,
            ..RawEntry::default()
        },
    ));
    b.push(file(5, "c.bin", 2 * MIB as u64, RawEntry::default()));
    b.push(file(6, "d.bin", 2 * MIB as u64, RawEntry::default()));
    b.push(file(7, "lonely.bin", 3 * MIB as u64, RawEntry::default()));
    b.push(file(8, "x.small", 100, RawEntry::default()));
    b.push(file(9, "y.small", 100, RawEntry::default()));
    // Two names of one file: one copy on disk, not a duplicate of itself.
    b.push(file(
        10,
        "link1.dll",
        4 * MIB as u64,
        RawEntry {
            hardlink: Some(77),
            ..RawEntry::default()
        },
    ));
    b.push(file(
        11,
        "link2.dll",
        4 * MIB as u64,
        RawEntry {
            hardlink: Some(77),
            ..RawEntry::default()
        },
    ));
    let t = b.finish().unwrap_or_else(|e| unreachable!("{e}"));
    let groups: Vec<Vec<String>> = same_size(&t, MIB as u64)
        .iter()
        .map(|g| names(&t, g))
        .collect();
    assert_eq!(
        groups,
        [vec!["a.iso", "b.iso"], vec!["c.bin", "d.bin"]],
        "biggest size first"
    );
}

#[test]
fn identical_files_are_found_and_confirmed() {
    let dir = sandbox("same");
    let a = content(3 * MIB, 1);
    write(&dir.join("a.bin"), &a);
    write(&dir.join(r"copy\a (1).bin"), &a);
    write(&dir.join(r"copy\deeper\a-again.bin"), &a);
    write(&dir.join("other.bin"), &content(3 * MIB, 2));
    let t = scan(&dir);
    let groups = find(&t, &opts(), &mut |_, _| {});
    assert_eq!(groups.len(), 1, "{groups:?}");
    let g = &groups[0];
    assert_eq!(names(&t, &g.files), ["a (1).bin", "a-again.bin", "a.bin"]);
    assert_eq!(
        (g.size, g.wasted(), g.exact),
        (3 * MIB as u64, 6 * MIB as u64, false)
    );
    let sure = confirm(&t, g);
    assert_eq!(sure.len(), 1);
    assert!(sure[0].exact);
    assert_eq!(sure[0].files.len(), 3);
}

#[test]
fn a_difference_the_fingerprint_misses_is_caught_by_confirming() {
    let dir = sandbox("probable");
    let a = content(MIB, 3);
    let mut b = a.clone();
    b[200_000] ^= 0xFF; // between the parts the quick fingerprint reads
    write(&dir.join("a.bin"), &a);
    write(&dir.join("b.bin"), &b);
    let t = scan(&dir);
    let groups = find(&t, &opts(), &mut |_, _| {});
    assert_eq!(groups.len(), 1, "probable duplicates");
    assert!(confirm(&t, &groups[0]).is_empty(), "not really the same");
}

#[test]
fn biggest_savings_come_first_and_vanished_files_are_left_out() {
    let dir = sandbox("order");
    let small = content(MIB, 4);
    let big = content(2 * MIB, 5);
    for n in ["s1", "s2", "s3", "s4"] {
        write(&dir.join(n), &small); // 3 MiB wasted
    }
    write(&dir.join("b1"), &big);
    write(&dir.join("b2"), &big); // 2 MiB wasted
    write(&dir.join("gone1"), &content(4 * MIB, 6));
    write(&dir.join("gone2"), &content(4 * MIB, 6));
    let t = scan(&dir);
    fs::remove_file(dir.join("gone2")).unwrap_or_else(|e| unreachable!("{e}"));
    let mut seen = 0;
    let groups = find(&t, &opts(), &mut |done, total| {
        assert!(done <= total);
        seen = done;
    });
    let firsts: Vec<String> = groups
        .iter()
        .map(|g| names(&t, &g.files)[0].clone())
        .collect();
    assert_eq!(firsts, ["s1", "b1"]);
    assert_eq!(seen, 8, "every candidate was read (or tried)");
}

#[test]
fn cancelling_stops_with_nothing() {
    let dir = sandbox("cancel");
    let a = content(MIB, 7);
    write(&dir.join("a"), &a);
    write(&dir.join("b"), &a);
    let t = scan(&dir);
    let cancel = AtomicBool::new(true);
    let groups = find(
        &t,
        &Options {
            min_size: MIB as u64,
            cancel: &cancel,
        },
        &mut |_, _| {},
    );
    assert!(groups.is_empty());
}
