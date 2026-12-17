//! Safe delete: after items are moved to the Recycle Bin, the Tree is updated to
//! match a fresh Scan without them.

mod fuzz;

use std::collections::BTreeMap;

use fuzz::check_tree;
use shifttree_core::{EntryKind, RawEntry, SizeKind, Tree, TreeBuilder};

fn file(key: u64, parent: u64, name: &str, size: u64) -> RawEntry {
    RawEntry {
        key,
        parent,
        name: name.into(),
        kind: EntryKind::File,
        on_disk: size,
        logical: size / 2,
        ..RawEntry::default()
    }
}
fn folder(key: u64, parent: u64, name: &str) -> RawEntry {
    RawEntry {
        key,
        parent,
        name: name.into(),
        kind: EntryKind::Folder,
        on_disk: 4096,
        logical: 0,
        ..RawEntry::default()
    }
}

/// Every entry of the sample except those whose keys are in `skip` (and what is in them).
fn sample(skip: &[u64]) -> Tree {
    let all = vec![
        folder(2, 1, "web"),
        folder(3, 2, "node_modules"),
        file(4, 3, "a.js", 5000),
        file(5, 3, "b.js", 7000),
        file(6, 2, "app.js", 300),
        folder(7, 1, "tmp"),
        file(8, 7, "x.tmp", 900),
        file(9, 7, "y.tmp", 100),
        RawEntry {
            hardlink: Some(77),
            ..file(10, 7, "a-link.dll", 800)
        },
        RawEntry {
            hardlink: Some(77),
            ..file(11, 2, "b-link.dll", 800)
        },
        RawEntry {
            exact_name: Some(vec![0x7A, 0xD800]),
            ..file(12, 1, "z\u{FFFD}", 64)
        },
    ];
    let mut gone: Vec<u64> = skip.to_vec();
    let mut b = TreeBuilder::new("D:", 1);
    for e in all {
        if gone.contains(&e.parent) {
            gone.push(e.key);
        }
        if !gone.contains(&e.key) {
            b.push(e);
        }
    }
    let mut t = b.finish().unwrap_or_else(|e| unreachable!("{e}"));
    t.add_unknown(t.size(t.root(), SizeKind::OnDisk) + 1000);
    t
}

/// path → (on disk, logical, files, is a hardlink of)
fn shape(t: &Tree) -> BTreeMap<String, (u64, u64, u64, Option<String>)> {
    (0..t.len() as u32)
        .filter_map(|i| t.entry(i))
        .map(|e| {
            let link = t.hardlink_primary(e).map(|p| t.path(p));
            (
                t.path(e),
                (
                    t.size(e, SizeKind::OnDisk),
                    t.size(e, SizeKind::Logical),
                    t.file_count(e),
                    link,
                ),
            )
        })
        .collect()
}

fn id_of(t: &Tree, path: &str) -> shifttree_core::EntryId {
    (0..t.len() as u32)
        .filter_map(|i| t.entry(i))
        .find(|&e| t.path(e) == path)
        .unwrap_or_else(|| unreachable!("no {path}"))
}

#[test]
fn removing_items_gives_the_tree_a_fresh_scan_would() {
    let t = sample(&[]);
    let remove = [
        id_of(&t, r"D:\web\node_modules"),
        id_of(&t, r"D:\tmp\x.tmp"),
    ];
    let (after, remap) = t.without(&remove);
    assert_eq!(check_tree(&after), Ok(()));
    // The `<Unknown>` space is not on any removed item, so it stays as it was.
    let mut fresh = sample(&[3, 8]);
    let _ = &mut fresh;
    assert_eq!(shape(&after), shape(&fresh));
    // Old ids map to the same paths; removed ones to nothing.
    for i in 0..t.len() as u32 {
        let Some(old) = t.entry(i) else { continue };
        match remap.get(old) {
            Some(new) => assert_eq!(after.path(new), t.path(old)),
            None => assert!(
                t.path(old).starts_with(r"D:\web\node_modules") || t.path(old) == r"D:\tmp\x.tmp"
            ),
        }
    }
    assert!(after.size(after.root(), SizeKind::OnDisk) < t.size(t.root(), SizeKind::OnDisk));
}

#[test]
fn removing_a_hardlinks_credited_name_moves_the_credit_to_the_one_left() {
    let t = sample(&[]);
    let a = id_of(&t, r"D:\tmp\a-link.dll");
    let b = id_of(&t, r"D:\web\b-link.dll");
    // a-link sorts first (D:\tmp\… < D:\web\…), so it holds the size.
    assert_eq!(t.hardlink_primary(b), Some(a));
    let (after, _) = t.without(&[a]);
    assert_eq!(check_tree(&after), Ok(()));
    let b2 = id_of(&after, r"D:\web\b-link.dll");
    assert_eq!(
        after.size(b2, SizeKind::OnDisk),
        800,
        "the file is still on disk under its other name"
    );
    assert_eq!(after.hardlink_primary(b2), None);
    // Deleting one name of a hardlinked file frees nothing.
    assert_eq!(
        after.size(after.root(), SizeKind::OnDisk),
        t.size(t.root(), SizeKind::OnDisk)
    );
}

#[test]
fn removing_nothing_or_the_root_changes_nothing() {
    let t = sample(&[]);
    let (same, _) = t.without(&[]);
    assert_eq!(shape(&same), shape(&t));
    let (still, _) = t.without(&[t.root()]);
    assert_eq!(shape(&still), shape(&t));
    // Exact names survive with their entries.
    let z = id_of(&still, "D:\\z\u{FFFD}");
    assert_eq!(still.os_name(z), t.os_name(id_of(&t, "D:\\z\u{FFFD}")));
}

#[test]
fn removing_from_a_big_tree_is_quick() {
    let mut b = TreeBuilder::new("D:", 1);
    let mut key = 2;
    let mut remove_keys = Vec::new();
    for f in 0..2000u64 {
        let fk = key;
        key += 1;
        b.push(folder(fk, 1, &format!("d{f}")));
        if f % 10 == 0 {
            remove_keys.push(fk);
        }
        for i in 0..500u64 {
            b.push(file(key, fk, &format!("f{i}"), 4096 + i));
            key += 1;
        }
    }
    let t = b.finish().unwrap_or_else(|e| unreachable!("{e}"));
    let remove: Vec<_> = (0..t.len() as u32)
        .filter_map(|i| t.entry(i))
        .filter(|&e| {
            t.parent(e) == Some(t.root())
                && t.name(e)[1..].parse::<u64>().is_ok_and(|n| n % 10 == 0)
        })
        .collect();
    assert_eq!(remove.len(), 200);
    let started = std::time::Instant::now();
    let (after, _) = t.without(&remove);
    let took = started.elapsed();
    assert_eq!(after.len(), t.len() - 200 * 501);
    println!("{} entries: {took:?}", t.len());
    assert!(
        took < std::time::Duration::from_millis(if cfg!(debug_assertions) { 3000 } else { 300 })
    );
}
