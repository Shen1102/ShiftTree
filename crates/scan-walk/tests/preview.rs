//! P1: the live preview a Walk Scan fills while it runs. At the end it must agree
//! with the finished Tree.
mod common;

use std::sync::Arc;

use common::{temp_root, write};
use scan_walk::{LivePreview, PreviewRow, RowKind, WalkOptions, fold_rows, walk};
use shifttree_core::{EntryKind, SizeKind};

fn row(name: &str, on_disk: u64, done: bool) -> PreviewRow {
    PreviewRow {
        name: name.into(),
        kind: RowKind::Folder,
        on_disk,
        logical: on_disk + 1,
        files: 1,
        done,
    }
}

#[test]
fn at_the_end_every_row_matches_its_top_level_folder() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"games\a.bin"), 50_000)?;
    write(&root.join(r"games\b.bin"), 20_000)?;
    write(&root.join(r"docs\work\deep\report.bin"), 9_000)?;
    write(&root.join(r"docs\notes.bin"), 3_000)?;
    std::fs::create_dir(root.join("empty"))?;
    write(&root.join("loose1.bin"), 7_000)?;
    write(&root.join("loose2.bin"), 1_000)?;

    let preview = Arc::new(LivePreview::default());
    let opts = WalkOptions {
        preview: Some(preview.clone()),
        ..Default::default()
    };
    let t = walk(root, &opts)?.tree;
    let rows = preview.rows(128);

    let folders: Vec<&PreviewRow> = rows.iter().filter(|r| r.kind == RowKind::Folder).collect();
    let names: Vec<&str> = folders.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["games", "docs", "empty"], "largest first");
    for r in &folders {
        let id = t
            .child_named(t.root(), &r.name)
            .ok_or("folder missing from Tree")?;
        assert_eq!(r.on_disk, t.size(id, SizeKind::OnDisk), "{}", r.name);
        assert_eq!(r.logical, t.size(id, SizeKind::Logical), "{}", r.name);
        assert_eq!(r.files, t.file_count(id), "{}", r.name);
        assert!(r.done, "{} is finished", r.name);
    }

    let loose = rows
        .iter()
        .find(|r| r.kind == RowKind::LooseFiles)
        .ok_or("no loose-files row")?;
    let loose_files = t
        .children(t.root())
        .filter(|&c| t.kind(c) == EntryKind::File);
    assert_eq!(loose.logical, 8_000);
    assert_eq!(
        loose.on_disk,
        loose_files
            .map(|c| t.size(c, SizeKind::OnDisk))
            .sum::<u64>()
    );
    assert_eq!(loose.files, 2);
    assert!(loose.done);
    assert!(
        rows.iter().all(|r| r.kind != RowKind::Other),
        "no Other with 3 folders"
    );
    Ok(())
}

#[test]
fn more_than_the_limit_folds_the_smallest_into_other() {
    let rows: Vec<PreviewRow> = (1..=130)
        .map(|i| row(&format!("f{i}"), i * 10, i != 2))
        .collect();
    let shown = fold_rows(rows, 128);

    assert_eq!(shown.len(), 129);
    assert_eq!(shown[0].name, "f130");
    assert_eq!(shown[127].name, "f3");
    let other = &shown[128];
    assert_eq!(other.kind, RowKind::Other);
    assert_eq!(other.on_disk, 10 + 20);
    assert_eq!(other.logical, 11 + 21);
    assert_eq!(other.files, 2);
    assert!(!other.done, "f2 is still being counted");
}

#[test]
fn the_loose_files_row_is_kept_outside_the_limit() {
    let mut rows: Vec<PreviewRow> = (1..=3).map(|i| row(&format!("f{i}"), i, true)).collect();
    rows.push(PreviewRow {
        kind: RowKind::LooseFiles,
        ..row("", 1, true)
    });
    let shown = fold_rows(rows, 2);
    let kinds: Vec<RowKind> = shown.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [
            RowKind::Folder,
            RowKind::Folder,
            RowKind::LooseFiles,
            RowKind::Other
        ]
    );
}

#[test]
fn a_scan_without_a_preview_still_works() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    write(&dir.path().join(r"a\b.bin"), 100)?;
    let t = walk(dir.path(), &WalkOptions::default())?.tree;
    assert_eq!(t.size(t.root(), SizeKind::Logical), 100);
    Ok(())
}
