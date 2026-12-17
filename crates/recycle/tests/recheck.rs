//! Safe delete T1: each item is checked against the disk just before it is deleted.
#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use recycle::recheck;
use rules::{Places, Protected};
use shifttree_core::{EntryId, Tree};

/// A fresh folder in the build folder (on D:), for one test.
fn sandbox(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("recheck")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap_or_else(|e| unreachable!("{e}"));
    dir
}

fn write(path: &Path, bytes: usize) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap_or_else(|e| unreachable!("{e}"));
    }
    fs::write(path, vec![7u8; bytes]).unwrap_or_else(|e| unreachable!("{e}"));
}

fn scan(dir: &Path) -> Tree {
    scan_walk::walk(dir, &scan_walk::WalkOptions::default())
        .unwrap_or_else(|e| unreachable!("{e}"))
        .tree
}

fn find(t: &Tree, name: &str) -> EntryId {
    (0..t.len() as u32)
        .filter_map(|i| t.entry(i))
        .find(|&e| t.name(e) == name)
        .unwrap_or_else(|| unreachable!("no {name}"))
}

fn nothing_protected() -> Protected {
    Protected::new(&Places::default())
}

fn skipped(r: Result<u64, String>, why: &str) {
    match r {
        Err(e) => assert!(e.contains(why), "{e:?} lacks {why:?}"),
        Ok(n) => unreachable!("not skipped ({n} bytes); expected {why:?}"),
    }
}

#[test]
fn an_unchanged_item_passes_with_its_size_now() {
    let dir = sandbox("unchanged");
    write(&dir.join("cache").join("a.bin"), 10_000);
    write(&dir.join("b.tmp"), 5000);
    let t = scan(&dir);
    let p = nothing_protected();
    assert!(recheck(&t, find(&t, "cache"), &p).is_ok_and(|n| n >= 10_000));
    assert!(recheck(&t, find(&t, "b.tmp"), &p).is_ok_and(|n| n >= 5000));
}

#[test]
fn a_small_change_is_normal_for_caches() {
    let dir = sandbox("grew-a-little");
    write(&dir.join("cache").join("a.bin"), 1 << 20);
    let t = scan(&dir);
    write(&dir.join("cache").join("b.bin"), 1 << 20);
    assert!(recheck(&t, find(&t, "cache"), &nothing_protected()).is_ok_and(|n| n >= 2 << 20));
}

#[test]
fn a_vanished_item_is_skipped() {
    let dir = sandbox("vanished");
    write(&dir.join("gone.tmp"), 100);
    let t = scan(&dir);
    fs::remove_file(dir.join("gone.tmp")).unwrap_or_else(|e| unreachable!("{e}"));
    skipped(
        recheck(&t, find(&t, "gone.tmp"), &nothing_protected()),
        "no longer there",
    );
}

#[test]
fn a_folder_that_became_a_file_is_skipped() {
    let dir = sandbox("became-file");
    write(&dir.join("thing").join("a.bin"), 100);
    let t = scan(&dir);
    fs::remove_dir_all(dir.join("thing")).unwrap_or_else(|e| unreachable!("{e}"));
    write(&dir.join("thing"), 100);
    skipped(
        recheck(&t, find(&t, "thing"), &nothing_protected()),
        "now a file",
    );
}

#[test]
fn a_folder_that_became_a_junction_is_skipped() {
    let dir = sandbox("became-junction");
    write(&dir.join("cache").join("a.bin"), 100);
    write(&dir.join("elsewhere").join("keep.txt"), 100);
    let t = scan(&dir);
    fs::remove_dir_all(dir.join("cache")).unwrap_or_else(|e| unreachable!("{e}"));
    let made = Command::new("cmd")
        .args([
            "/c",
            "mklink",
            "/J",
            &dir.join("cache").display().to_string(),
            &dir.join("elsewhere").display().to_string(),
        ])
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(made);
    skipped(
        recheck(&t, find(&t, "cache"), &nothing_protected()),
        "now a link",
    );
    let _ = fs::remove_dir(dir.join("cache"));
}

#[test]
fn something_big_and_new_inside_is_skipped() {
    let dir = sandbox("grew-a-lot");
    write(&dir.join("cache").join("a.bin"), 1 << 20);
    let t = scan(&dir);
    let big =
        fs::File::create(dir.join("cache").join("new.bin")).unwrap_or_else(|e| unreachable!("{e}"));
    big.set_len(200 << 20)
        .unwrap_or_else(|e| unreachable!("{e}"));
    drop(big);
    skipped(
        recheck(&t, find(&t, "cache"), &nothing_protected()),
        "grew by",
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_item_now_in_a_forbidden_place_is_skipped() {
    let dir = sandbox("forbidden");
    write(&dir.join("data").join("a.bin"), 100);
    let t = scan(&dir);
    let p = Protected::new(&Places {
        own: vec![(dir.join("data"), "ShiftTree's data folder".into())],
        drives: vec!['C', 'D'],
        ..Places::default()
    });
    skipped(recheck(&t, find(&t, "data"), &p), "ShiftTree's data folder");
}

#[test]
fn an_item_holding_files_kept_online_is_skipped() {
    use shifttree_core::{EntryKind, RawEntry, TreeBuilder};
    // Deleting an online-only file (OneDrive and the like) frees nothing here and
    // deletes it from the cloud too.
    let mut b = TreeBuilder::new(r"D:\nowhere-real", 1);
    b.push(RawEntry {
        key: 2,
        parent: 1,
        name: "cache".into(),
        kind: EntryKind::Folder,
        ..RawEntry::default()
    });
    b.push(RawEntry {
        key: 3,
        parent: 2,
        name: "local.bin".into(),
        on_disk: 4096,
        ..RawEntry::default()
    });
    b.push(RawEntry {
        key: 4,
        parent: 2,
        name: "online.docx".into(),
        cloud_placeholder: true,
        ..RawEntry::default()
    });
    b.push(RawEntry {
        key: 5,
        parent: 1,
        name: "plain".into(),
        kind: EntryKind::Folder,
        ..RawEntry::default()
    });
    let t = b.finish().unwrap_or_else(|e| unreachable!("{e}"));
    skipped(
        recheck(&t, find(&t, "cache"), &nothing_protected()),
        "kept online",
    );
    skipped(
        recheck(&t, find(&t, "online.docx"), &nothing_protected()),
        "kept online",
    );
    // Without any, it goes on to the disk checks (here: not there).
    skipped(
        recheck(&t, find(&t, "plain"), &nothing_protected()),
        "no longer there",
    );
}
