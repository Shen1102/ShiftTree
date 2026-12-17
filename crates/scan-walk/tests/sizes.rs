mod common;

use common::{cluster_size, round_up, temp_root, write};
use scan_walk::{WalkOptions, walk};
use shifttree_core::SizeKind;

#[test]
fn a_walk_scan_reports_every_file_with_logical_and_on_disk_sizes()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join("a.bin"), 10_000)?;
    write(&root.join(r"sub\b.bin"), 5_000)?;
    write(&root.join(r"sub\deep\c.bin"), 100_000)?;
    let cluster = cluster_size(root)?;

    let result = walk(root, &WalkOptions::default())?;
    let t = &result.tree;
    let r = t.root();

    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
    assert_eq!(t.file_count(r), 3);
    assert_eq!(t.size(r, SizeKind::Logical), 115_000);
    let expected_on_disk =
        round_up(10_000, cluster) + round_up(5_000, cluster) + round_up(100_000, cluster);
    assert_eq!(t.size(r, SizeKind::OnDisk), expected_on_disk);

    let sub = t.child_named(r, "sub").ok_or("no sub")?;
    let deep = t.child_named(sub, "deep").ok_or("no deep")?;
    assert_eq!(t.size(deep, SizeKind::Logical), 100_000);
    assert_eq!(
        t.size(sub, SizeKind::OnDisk),
        round_up(5_000, cluster) + round_up(100_000, cluster)
    );
    assert_eq!(
        t.path(t.child_named(deep, "c.bin").ok_or("no c.bin")?),
        format!(r"{}\sub\deep\c.bin", root.display())
    );
    Ok(())
}

#[test]
fn progress_counts_every_entry_found() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    write(&dir.path().join(r"x\y\z.bin"), 10)?;
    write(&dir.path().join("w.bin"), 10)?;
    let opts = WalkOptions::default();
    let result = walk(dir.path(), &opts)?;
    // x, y, z.bin, w.bin
    assert_eq!(opts.progress.load(std::sync::atomic::Ordering::Relaxed), 4);
    assert_eq!(result.tree.len(), 5, "plus the root");
    Ok(())
}

#[test]
fn an_empty_folder_scans_as_an_empty_tree() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    let result = walk(dir.path(), &WalkOptions::default())?;
    assert_eq!(result.tree.len(), 1);
    assert_eq!(result.tree.size(result.tree.root(), SizeKind::OnDisk), 0);
    Ok(())
}

#[test]
fn a_missing_root_folder_is_an_error() {
    assert!(
        walk(
            std::path::Path::new(r"D:\definitely\not\here"),
            &WalkOptions::default()
        )
        .is_err()
    );
}

#[test]
fn a_file_stored_inside_its_mft_record_uses_no_space_on_disk()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    let root = dir.path();
    std::fs::write(root.join("tiny.txt"), b"lives inside its MFT record")?;
    write(&root.join("big.bin"), 10_000)?;
    let cluster = cluster_size(root)?;

    let t = walk(root, &WalkOptions::default())?.tree;
    let tiny = t.child_named(t.root(), "tiny.txt").ok_or("no tiny")?;
    assert_eq!(t.size(tiny, SizeKind::Logical), 27);
    assert_eq!(
        t.size(tiny, SizeKind::OnDisk),
        0,
        "ADR 0007: resident data counts 0"
    );
    assert_eq!(
        t.size(t.root(), SizeKind::OnDisk),
        round_up(10_000, cluster)
    );
    Ok(())
}

#[test]
fn modified_times_are_read_and_a_folder_has_its_newest() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::{Duration, UNIX_EPOCH};
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"cache\old.bin"), 100)?;
    write(&root.join(r"cache\new.bin"), 100)?;
    let set = |p: &str, secs: u64| -> std::io::Result<()> {
        std::fs::OpenOptions::new()
            .write(true)
            .open(root.join(p))?
            .set_modified(UNIX_EPOCH + Duration::from_secs(secs))
    };
    set(r"cache\old.bin", 1_600_000_000)?;
    set(r"cache\new.bin", 1_700_000_000)?;
    let t = walk(root, &WalkOptions::default())?.tree;
    let cache = t.child_named(t.root(), "cache").ok_or("no cache")?;
    let old = t.child_named(cache, "old.bin").ok_or("no old")?;
    assert_eq!(t.modified(old), Some(1_600_000_000));
    // The folder itself changed just now (files were added), which is newer still.
    assert!(t.modified(cache).is_some_and(|m| m >= 1_700_000_000));
    assert_eq!(
        scan_walk::sys::unix_seconds(0x01d9_0000_0001_0000),
        Some(1_669_292_798)
    );
    assert_eq!(
        scan_walk::sys::unix_seconds(0),
        None,
        "before 1970: not known"
    );
    Ok(())
}
