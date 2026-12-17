use shifttree_core::{EntryKind, RawEntry, SizeKind, TreeBuilder};

const ROOT: u64 = 5;

fn file(key: u64, parent: u64, name: &str, logical: u64, on_disk: u64) -> RawEntry {
    RawEntry {
        key,
        parent,
        name: name.into(),
        kind: EntryKind::File,
        logical,
        on_disk,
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

#[test]
fn folder_sizes_roll_up_from_their_files() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(folder(10, ROOT, "Games"));
    b.push(file(11, 10, "a.pak", 1000, 4096));
    b.push(file(12, 10, "b.pak", 3000, 4096));
    b.push(file(13, ROOT, "notes.txt", 10, 0));
    let tree = b.finish()?;

    let root = tree.root();
    assert_eq!(tree.size(root, SizeKind::OnDisk), 8192);
    assert_eq!(tree.size(root, SizeKind::Logical), 4010);
    assert_eq!(tree.file_count(root), 3);

    let games = tree.child_named(root, "Games").ok_or("no Games")?;
    assert_eq!(tree.size(games, SizeKind::OnDisk), 8192);
    assert_eq!(tree.file_count(games), 2);
    assert_eq!(tree.path(games), r"C:\Games");
    Ok(())
}

#[test]
fn entries_may_arrive_before_their_parent_folder() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(file(21, 20, "deep.bin", 5, 4096));
    b.push(folder(20, 10, "Inner"));
    b.push(folder(10, ROOT, "Outer"));
    let tree = b.finish()?;

    let outer = tree.child_named(tree.root(), "Outer").ok_or("no Outer")?;
    let inner = tree.child_named(outer, "Inner").ok_or("no Inner")?;
    assert_eq!(tree.size(outer, SizeKind::OnDisk), 4096);
    assert_eq!(tree.path(inner), r"C:\Outer\Inner");
    Ok(())
}

#[test]
fn entries_whose_parent_is_missing_go_under_orphaned_files()
-> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(file(30, 999, "lost.dat", 100, 4096));
    b.push(file(31, ROOT, "kept.txt", 1, 4096));
    let tree = b.finish()?;

    let root = tree.root();
    assert_eq!(
        tree.size(root, SizeKind::OnDisk),
        8192,
        "orphans still count towards the Volume"
    );
    let orphans = tree
        .child_named(root, "<Orphaned files>")
        .ok_or("no orphan folder")?;
    assert_eq!(tree.file_count(orphans), 1);
    assert!(tree.child_named(orphans, "lost.dat").is_some());
    assert!(tree.child_named(root, "lost.dat").is_none());
    Ok(())
}

#[test]
fn no_orphan_folder_when_nothing_is_orphaned() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(file(31, ROOT, "kept.txt", 1, 4096));
    let tree = b.finish()?;
    assert!(tree.child_named(tree.root(), "<Orphaned files>").is_none());
    Ok(())
}

#[test]
fn folders_in_a_parent_loop_are_treated_as_orphaned() -> Result<(), Box<dyn std::error::Error>> {
    // A damaged MFT: 40 says its parent is 41, and 41 says its parent is 40.
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(folder(40, 41, "Loop A"));
    b.push(folder(41, 40, "Loop B"));
    b.push(file(42, 41, "inside.bin", 7, 4096));
    b.push(folder(43, 43, "Self parent"));
    let tree = b.finish()?;

    let root = tree.root();
    assert_eq!(tree.size(root, SizeKind::OnDisk), 4096);
    assert_eq!(tree.file_count(root), 1);
    let orphans = tree
        .child_named(root, "<Orphaned files>")
        .ok_or("no orphan folder")?;
    assert!(tree.child_named(orphans, "Self parent").is_some());
    let reachable = tree.children(orphans).count();
    assert!(
        reachable >= 2,
        "loop members hang under the orphan folder, got {reachable}"
    );
    Ok(())
}

#[test]
fn cloud_placeholders_take_no_space_on_disk() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(folder(50, ROOT, "OneDrive"));
    b.push(RawEntry {
        cloud_placeholder: true,
        ..file(51, 50, "video.mp4", 2_000_000, 4096)
    });
    b.push(file(52, 50, "local.txt", 10, 4096));
    let tree = b.finish()?;

    let od = tree
        .child_named(tree.root(), "OneDrive")
        .ok_or("no OneDrive")?;
    let video = tree.child_named(od, "video.mp4").ok_or("no video")?;
    assert!(tree.is_cloud_placeholder(video));
    assert_eq!(tree.size(video, SizeKind::OnDisk), 0);
    assert_eq!(tree.size(video, SizeKind::Logical), 2_000_000);
    assert_eq!(tree.size(od, SizeKind::OnDisk), 4096);
    Ok(())
}

#[test]
fn a_hardlinked_file_is_counted_once_at_its_alphabetically_first_path()
-> Result<(), Box<dyn std::error::Error>> {
    // One 4 KiB file with three names. The scanner reports the same file identity (77) for each.
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(folder(60, ROOT, "beta"));
    b.push(folder(61, ROOT, "Alpha"));
    b.push(RawEntry {
        hardlink: Some(77),
        ..file(62, 60, "lib.dll", 3000, 4096)
    });
    b.push(RawEntry {
        hardlink: Some(77),
        ..file(63, 61, "z.dll", 3000, 4096)
    });
    b.push(RawEntry {
        hardlink: Some(77),
        ..file(64, 61, "a.dll", 3000, 4096)
    });
    let tree = b.finish()?;

    let root = tree.root();
    assert_eq!(
        tree.size(root, SizeKind::OnDisk),
        4096,
        "counted once for the Volume"
    );
    assert_eq!(tree.size(root, SizeKind::Logical), 3000);
    assert_eq!(tree.file_count(root), 1);

    let alpha = tree.child_named(root, "Alpha").ok_or("no Alpha")?;
    let beta = tree.child_named(root, "beta").ok_or("no beta")?;
    let primary = tree.child_named(alpha, "a.dll").ok_or("no a.dll")?;
    let other = tree.child_named(beta, "lib.dll").ok_or("no lib.dll")?;

    assert_eq!(tree.size(alpha, SizeKind::OnDisk), 4096);
    assert_eq!(tree.size(beta, SizeKind::OnDisk), 0);
    assert_eq!(tree.hardlink_primary(other), Some(primary));
    assert_eq!(tree.hardlink_primary(primary), None);
    assert_eq!(
        tree.size(
            tree.child_named(alpha, "z.dll").ok_or("no z.dll")?,
            SizeKind::OnDisk
        ),
        0
    );
    Ok(())
}

#[test]
fn children_are_listed_largest_first_then_by_name() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(file(70, ROOT, "small", 1, 4096));
    b.push(folder(71, ROOT, "big"));
    b.push(file(72, 71, "x", 1, 8192 * 4));
    b.push(file(73, ROOT, "b-medium", 1, 8192));
    b.push(file(74, ROOT, "a-medium", 1, 8192));
    let tree = b.finish()?;

    let names: Vec<&str> = tree.children(tree.root()).map(|c| tree.name(c)).collect();
    assert_eq!(names, ["big", "a-medium", "b-medium", "small"]);
    Ok(())
}

#[test]
fn an_entry_can_be_found_again_by_its_index_but_only_in_range()
-> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(folder(80, ROOT, "only"));
    let tree = b.finish()?;
    let only = tree.child_named(tree.root(), "only").ok_or("no only")?;
    assert_eq!(tree.entry(only.index()), Some(only));
    assert!(tree.has_children(tree.root()));
    assert!(!tree.has_children(only));
    assert_eq!(tree.entry(2), None);
    assert_eq!(tree.entry(u32::MAX), None);
    Ok(())
}

#[test]
fn a_folder_was_last_changed_when_anything_inside_it_was() -> Result<(), Box<dyn std::error::Error>>
{
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(RawEntry {
        modified: 1_000,
        ..folder(10, ROOT, "cache")
    });
    b.push(RawEntry {
        modified: 5_000,
        ..file(11, 10, "new.bin", 1, 1)
    });
    b.push(RawEntry {
        modified: 2_000,
        ..file(12, 10, "old.bin", 1, 1)
    });
    b.push(folder(20, ROOT, "empty"));
    b.push(RawEntry {
        modified: 3_000,
        ..file(13, ROOT, "notes.txt", 1, 1)
    });
    let t = b.finish()?;
    let id = |n: &str| {
        (0..t.len() as u32)
            .find_map(|i| t.entry(i).filter(|&e| t.name(e) == n))
            .ok_or(n.to_string())
    };
    assert_eq!(t.modified(id("old.bin")?), Some(2_000));
    assert_eq!(t.modified(id("cache")?), Some(5_000), "its newest file");
    assert_eq!(t.modified(t.root()), Some(5_000));
    assert_eq!(t.modified(id("empty")?), None, "not known");
    Ok(())
}
