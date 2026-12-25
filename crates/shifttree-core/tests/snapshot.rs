mod fuzz;

use shifttree_core::{EntryKind, RawEntry, SizeKind, Snapshot, SnapshotError, Tree, TreeBuilder};

const ROOT: u64 = 5;

fn sample_tree() -> Result<Tree, Box<dyn std::error::Error>> {
    let f = |key, parent, name: &str, on_disk| RawEntry {
        key,
        parent,
        name: name.into(),
        kind: EntryKind::File,
        logical: on_disk / 2,
        on_disk,
        ..RawEntry::default()
    };
    let mut b = TreeBuilder::new("D:", ROOT);
    b.push(RawEntry {
        key: 10,
        parent: ROOT,
        name: "Projects".into(),
        kind: EntryKind::Folder,
        ..RawEntry::default()
    });
    b.push(f(11, 10, "résumé.pdf", 8192));
    b.push(RawEntry {
        hardlink: Some(9),
        ..f(12, 10, "a.bin", 4096)
    });
    b.push(RawEntry {
        hardlink: Some(9),
        ..f(13, ROOT, "b.bin", 4096)
    });
    b.push(RawEntry {
        cloud_placeholder: true,
        ..f(14, ROOT, "cloud.mp4", 1 << 30)
    });
    b.push(f(15, 404, "lost.tmp", 4096));
    Ok(b.finish()?)
}

#[test]
fn a_snapshot_reads_back_exactly_as_written() -> Result<(), Box<dyn std::error::Error>> {
    let snap = Snapshot {
        taken_at: 1_797_140_000,
        tree: sample_tree()?,
    };
    let mut bytes = Vec::new();
    snap.write_to(&mut bytes)?;
    let back = Snapshot::read_from(bytes.as_slice())?;

    assert_eq!(back, snap);
    let t = &back.tree;
    assert_eq!(t.volume(), "D:");
    assert_eq!(t.size(t.root(), SizeKind::OnDisk), 8192 + 4096 + 4096);
    // D:\b.bin sorts before D:\Projects\a.bin, so a.bin is the uncredited Hardlink.
    let projects = t.child_named(t.root(), "Projects").ok_or("no Projects")?;
    let a_bin = t.child_named(projects, "a.bin").ok_or("no a.bin")?;
    assert_eq!(t.hardlink_primary(a_bin), t.child_named(t.root(), "b.bin"));
    Ok(())
}

#[test]
fn a_snapshot_is_much_smaller_than_its_raw_arrays() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("C:", ROOT);
    for i in 0..50_000u64 {
        b.push(RawEntry {
            key: 100 + i,
            parent: ROOT,
            name: format!("file-{i:06}.log"),
            on_disk: 4096,
            logical: 100,
            ..RawEntry::default()
        });
    }
    let snap = Snapshot {
        taken_at: 1,
        tree: b.finish()?,
    };
    let mut bytes = Vec::new();
    snap.write_to(&mut bytes)?;
    // ~40 bytes per Entry uncompressed; zstd should get well under 10.
    assert!(
        bytes.len() < 50_000 * 10,
        "snapshot was {} bytes",
        bytes.len()
    );
    Ok(())
}

fn written() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    Snapshot {
        taken_at: 1,
        tree: sample_tree()?,
    }
    .write_to(&mut bytes)?;
    Ok(bytes)
}

#[test]
fn a_file_that_is_not_a_snapshot_is_rejected() -> Result<(), Box<dyn std::error::Error>> {
    let err = Snapshot::read_from(&b"PK\x03\x04 definitely a zip file"[..]);
    assert!(matches!(err, Err(SnapshotError::NotASnapshot)), "{err:?}");
    Ok(())
}

#[test]
fn a_snapshot_from_a_newer_version_is_rejected() -> Result<(), Box<dyn std::error::Error>> {
    let mut bytes = written()?;
    bytes[8] = 200; // format version follows the 8-byte magic
    let err = Snapshot::read_from(bytes.as_slice());
    assert!(
        matches!(err, Err(SnapshotError::UnsupportedVersion(200))),
        "{err:?}"
    );
    Ok(())
}

#[test]
fn a_truncated_or_damaged_snapshot_is_an_error_never_a_crash()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = written()?;
    for cut in [9, 12, bytes.len() / 2, bytes.len() - 1] {
        assert!(
            Snapshot::read_from(&bytes[..cut]).is_err(),
            "cut at {cut} should fail"
        );
    }
    for i in 12..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[i] ^= 0xFF;
        let _ = Snapshot::read_from(damaged.as_slice()); // must return, not panic
    }
    Ok(())
}

#[test]
fn exact_names_survive_a_snapshot() -> Result<(), Box<dyn std::error::Error>> {
    use shifttree_core::{RawEntry, Snapshot, TreeBuilder};
    let mut b = TreeBuilder::new("D:", 0);
    b.push(RawEntry {
        key: 1,
        parent: 0,
        name: "bad\u{FFFD}".into(),
        exact_name: Some(vec![b'b' as u16, b'a' as u16, b'd' as u16, 0xDC00]),
        logical: 10,
        ..Default::default()
    });
    let tree = b.finish()?;
    let f = tree.children(tree.root()).next().ok_or("no entry")?;
    let mut bytes = Vec::new();
    Snapshot {
        taken_at: 1,
        tree: tree.clone(),
    }
    .write_to(&mut bytes)?;
    let back = Snapshot::read_from(&mut bytes.as_slice())?.tree;
    assert_eq!(back, tree);
    assert_eq!(back.os_path(f), tree.os_path(f));
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let units: Vec<u16> = back.os_path(f).as_os_str().encode_wide().collect();
        assert_eq!(
            units.last(),
            Some(&0xDC00),
            "the unpaired surrogate is still there"
        );
    }
    Ok(())
}

#[test]
fn modified_times_are_kept() -> Result<(), Box<dyn std::error::Error>> {
    use shifttree_core::{EntryKind, RawEntry, Snapshot, TreeBuilder};
    let mut b = TreeBuilder::new("C:", 1);
    b.push(RawEntry {
        key: 2,
        parent: 1,
        name: "a".into(),
        kind: EntryKind::File,
        on_disk: 10,
        modified: 1_700_000_000,
        ..RawEntry::default()
    });
    let snap = Snapshot {
        taken_at: 5,
        tree: b.finish()?,
    };
    let mut bytes = Vec::new();
    snap.write_to(&mut bytes)?;
    let back = Snapshot::read_from(bytes.as_slice())?;
    assert_eq!(back, snap);
    assert_eq!(back.tree.modified(back.tree.root()), Some(1_700_000_000));
    Ok(())
}

#[test]
fn files_saved_by_earlier_versions_load_the_same() {
    for (i, tree) in fuzz::seed_trees().into_iter().enumerate() {
        let old = fuzz::file_of(&fuzz::old_body(&tree, 7), 6);
        let old = Snapshot::read_from(old.as_slice()).unwrap_or_else(|e| unreachable!("{i}: {e}"));
        assert_eq!(old, Snapshot { taken_at: 7, tree }, "seed {i}");
    }
}

/// Sizes that break the usual pattern: smaller or far larger on disk than their
/// contents, as big as can be, and folders that take space themselves.
#[test]
fn unusual_sizes_and_times_survive_a_snapshot() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("D:", ROOT);
    let sizes = [
        (0, 0),
        (1, 0),
        (1, 4096),
        (4096, 4096),
        (4097, 8192),
        (1 << 40, 65_536),
        (10, 1 << 50),
        (u64::MAX / 4, u64::MAX / 4),
    ];
    for (i, (logical, on_disk)) in sizes.into_iter().enumerate() {
        let i = i as u64;
        b.push(RawEntry {
            key: 10 + i,
            parent: ROOT,
            name: format!("folder {i}"),
            kind: EntryKind::Folder,
            on_disk: 4096 * i,
            logical: i,
            ..RawEntry::default()
        });
        b.push(RawEntry {
            key: 100 + i,
            parent: 10 + i,
            name: "x".repeat(1 + 40 * i as usize),
            logical,
            on_disk,
            modified: if i.is_multiple_of(2) {
                u32::MAX - i as u32
            } else {
                0
            },
            ..RawEntry::default()
        });
    }
    let snap = Snapshot {
        taken_at: u64::MAX,
        tree: b.finish()?,
    };
    let mut bytes = Vec::new();
    snap.write_to(&mut bytes)?;
    assert_eq!(Snapshot::read_from(bytes.as_slice())?, snap);
    Ok(())
}
