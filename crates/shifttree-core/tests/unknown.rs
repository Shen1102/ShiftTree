//! `<Unknown>`: used space a Scan of a whole Volume could not attribute (roadmap 1.8).

use shifttree_core::{EntryKind, RawEntry, SizeKind, Snapshot, Tree, TreeBuilder, UNKNOWN};

const ROOT: u64 = 5;
const MB: u64 = 1 << 20;

fn sample() -> Result<Tree, Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("D:", ROOT);
    b.push(RawEntry {
        key: 10,
        parent: ROOT,
        name: "Games".into(),
        kind: EntryKind::Folder,
        ..RawEntry::default()
    });
    b.push(RawEntry {
        key: 11,
        parent: 10,
        name: "big.pak".into(),
        kind: EntryKind::File,
        logical: 9 * MB,
        on_disk: 9 * MB,
        ..RawEntry::default()
    });
    b.push(RawEntry {
        key: 12,
        parent: ROOT,
        name: "notes.txt".into(),
        kind: EntryKind::File,
        logical: MB,
        on_disk: MB,
        ..RawEntry::default()
    });
    Ok(b.finish()?)
}

#[test]
fn used_space_not_found_by_the_scan_becomes_unknown() -> Result<(), Box<dyn std::error::Error>> {
    let mut t = sample()?;
    t.add_unknown(15 * MB);

    let root = t.root();
    let unknown = t.child_named(root, UNKNOWN).ok_or("no <Unknown>")?;
    assert_eq!(t.size(unknown, SizeKind::OnDisk), 5 * MB);
    assert_eq!(
        t.size(unknown, SizeKind::Logical),
        0,
        "used space is not a logical size"
    );
    assert_eq!(t.file_count(unknown), 0);
    assert_eq!(
        t.size(root, SizeKind::OnDisk),
        15 * MB,
        "the total now matches the used space"
    );
    assert_eq!(t.size(root, SizeKind::Logical), 10 * MB);
    assert_eq!(t.file_count(root), 2);
    let order: Vec<&str> = t.children(root).map(|c| t.name(c)).collect();
    assert_eq!(
        order,
        ["Games", UNKNOWN, "notes.txt"],
        "placed by size like any Entry"
    );
    Ok(())
}

#[test]
fn nothing_is_added_when_the_scan_found_all_the_used_space()
-> Result<(), Box<dyn std::error::Error>> {
    for used in [10 * MB, 8 * MB, 0] {
        let mut t = sample()?;
        let before = t.clone();
        t.add_unknown(used);
        assert_eq!(t, before, "used = {used}");
    }
    Ok(())
}

#[test]
fn unknown_survives_saving_and_loading() -> Result<(), Box<dyn std::error::Error>> {
    let mut tree = sample()?;
    tree.add_unknown(12 * MB);
    let snap = Snapshot { taken_at: 1, tree };
    let mut bytes = Vec::new();
    snap.write_to(&mut bytes)?;
    let back = Snapshot::read_from(bytes.as_slice())?;
    assert_eq!(back, snap);
    let t = &back.tree;
    let unknown = t.child_named(t.root(), UNKNOWN).ok_or("no <Unknown>")?;
    assert_eq!(t.size(unknown, SizeKind::OnDisk), 2 * MB);
    Ok(())
}
