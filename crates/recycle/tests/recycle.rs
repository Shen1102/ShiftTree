//! Safe delete T3–T5, for real: tiny test files in the build folder on D: are moved to
//! D:'s Recycle Bin (a few KB stay there). Never anything else.
#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use recycle::{Bins, Outcome, WindowsBins, move_to_recycle_bin, recycle_bin_size};
use rules::{Places, Protected};
use shifttree_core::{EntryId, Tree};

fn sandbox(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("recycle")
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

fn protected() -> Protected {
    Protected::new(&Places::of_this_computer(Vec::new()))
}

fn d_bin_items() -> u64 {
    recycle_bin_size(r"D:\").map_or(0, |(_, items)| items)
}

#[test]
fn t3_files_and_folders_go_to_the_recycle_bin() {
    let dir = sandbox("moves");
    write(&dir.join("a.tmp"), 3000);
    write(&dir.join("cache").join("x.bin"), 5000);
    write(&dir.join("cache").join("y.bin"), 1000);
    write(&dir.join("keep.txt"), 10);
    let t = scan(&dir);
    let before = d_bin_items();
    let r = move_to_recycle_bin(
        &t,
        &[find(&t, "a.tmp"), find(&t, "cache")],
        &protected(),
        &WindowsBins,
        &AtomicBool::new(false),
        &mut |_, _| {},
    );
    for (id, o) in &r.results {
        assert!(matches!(o, Outcome::Moved { .. }), "{}: {o:?}", t.path(*id));
    }
    assert!(!dir.join("a.tmp").exists() && !dir.join("cache").exists());
    assert!(dir.join("keep.txt").exists(), "nothing else is touched");
    assert!(d_bin_items() >= before + 2, "they are in D:'s Recycle Bin");
    assert!(r.moved >= 9000);
    let d = r
        .drives
        .iter()
        .find(|d| d.root.eq_ignore_ascii_case(r"D:\"))
        .unwrap_or_else(|| unreachable!("{:?}", r.drives));
    assert!(
        d.free_before > 0 && d.free_after > 0 && d.bin_bytes > 0,
        "{d:?}"
    );
    assert!(!r.cancelled);
}

/// A free drive letter for `subst`, if any.
fn free_letter() -> Option<char> {
    ('P'..='Y')
        .rev()
        .find(|l| !Path::new(&format!("{l}:\\")).exists())
}

#[test]
fn t4_a_file_reached_through_a_subst_letter_goes_to_the_real_drives_bin() {
    let dir = sandbox("subst");
    write(&dir.join("inner").join("via-subst.tmp"), 2000);
    let Some(l) = free_letter() else { return };
    let letter = format!("{l}:");
    let ok = Command::new("subst")
        .args([letter.as_str(), &dir.display().to_string()])
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "subst failed");
    let t = scan(Path::new(&format!(r"{letter}\inner")));
    let before = d_bin_items();
    let r = move_to_recycle_bin(
        &t,
        &[find(&t, "via-subst.tmp")],
        &protected(),
        &WindowsBins,
        &AtomicBool::new(false),
        &mut |_, _| {},
    );
    let _ = Command::new("subst").args([letter.as_str(), "/d"]).status();
    assert!(
        matches!(r.results[0].1, Outcome::Moved { .. }),
        "{:?}",
        r.results
    );
    assert!(!dir.join("inner").join("via-subst.tmp").exists());
    assert!(d_bin_items() > before, "recycled, not deleted for good");
}

struct NoBin;
impl Bins for NoBin {
    fn can_take(&self, _real: &Path, _size: u64) -> Result<(), String> {
        Err("this drive has no Recycle Bin".into())
    }
}

#[test]
fn t4_an_item_on_a_drive_without_a_recycle_bin_is_skipped_and_kept() {
    let dir = sandbox("no-bin");
    write(&dir.join("stay.tmp"), 100);
    let t = scan(&dir);
    let r = move_to_recycle_bin(
        &t,
        &[find(&t, "stay.tmp")],
        &protected(),
        &NoBin,
        &AtomicBool::new(false),
        &mut |_, _| {},
    );
    assert!(
        matches!(&r.results[0].1, Outcome::Skipped(why) if why.contains("no Recycle Bin")),
        "{:?}",
        r.results
    );
    assert!(dir.join("stay.tmp").exists());
    assert_eq!(r.moved, 0);
}

#[test]
fn t4_a_file_in_use_fails_alone_and_the_next_still_moves() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = sandbox("in-use");
    write(&dir.join("locked.tmp"), 100);
    write(&dir.join("free.tmp"), 100);
    let t = scan(&dir);
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.join("locked.tmp"))
        .unwrap_or_else(|e| unreachable!("{e}"));
    let r = move_to_recycle_bin(
        &t,
        &[find(&t, "locked.tmp"), find(&t, "free.tmp")],
        &protected(),
        &WindowsBins,
        &AtomicBool::new(false),
        &mut |_, _| {},
    );
    drop(held);
    assert!(
        matches!(&r.results[0].1, Outcome::Failed(why) if why.contains("in use")),
        "{:?}",
        r.results
    );
    assert!(
        matches!(r.results[1].1, Outcome::Moved { .. }),
        "{:?}",
        r.results
    );
    assert!(dir.join("locked.tmp").exists());
    assert!(!dir.join("free.tmp").exists());
}

#[test]
fn t5_cancelling_stops_before_the_next_item() {
    let dir = sandbox("cancel");
    for n in ["1.tmp", "2.tmp", "3.tmp"] {
        write(&dir.join(n), 100);
    }
    let t = scan(&dir);
    let cancel = AtomicBool::new(false);
    let ids = [find(&t, "1.tmp"), find(&t, "2.tmp"), find(&t, "3.tmp")];
    let mut seen = Vec::new();
    let r = move_to_recycle_bin(
        &t,
        &ids,
        &protected(),
        &WindowsBins,
        &cancel,
        &mut |done, total| {
            seen.push((done, total));
            if done == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    );
    assert!(r.cancelled);
    assert!(matches!(r.results[0].1, Outcome::Moved { .. }));
    assert!(
        r.results[1..]
            .iter()
            .all(|(_, o)| matches!(o, Outcome::Skipped(w) if w.contains("cancelled"))),
        "{:?}",
        r.results
    );
    assert!(dir.join("2.tmp").exists() && dir.join("3.tmp").exists());
    assert_eq!(seen.first(), Some(&(1, 3)));
}

#[test]
fn t5_skipped_items_say_why_and_protected_ones_are_never_moved() {
    let dir = sandbox("reasons");
    write(&dir.join("gone.tmp"), 100);
    write(&dir.join("mine").join("data.bin"), 100);
    let t = scan(&dir);
    fs::remove_file(dir.join("gone.tmp")).unwrap_or_else(|e| unreachable!("{e}"));
    let p = Protected::new(&Places::of_this_computer(vec![(
        dir.join("mine"),
        "ShiftTree's data folder".into(),
    )]));
    let r = move_to_recycle_bin(
        &t,
        &[find(&t, "gone.tmp"), find(&t, "mine")],
        &p,
        &WindowsBins,
        &AtomicBool::new(false),
        &mut |_, _| {},
    );
    assert!(
        matches!(&r.results[0].1, Outcome::Skipped(w) if w.contains("no longer there")),
        "{:?}",
        r.results
    );
    assert!(
        matches!(&r.results[1].1, Outcome::Skipped(w) if w.contains("protected")),
        "{:?}",
        r.results
    );
    assert!(dir.join("mine").join("data.bin").exists());
}

#[test]
fn the_windows_bins_know_this_computers_drives() {
    let dir = sandbox("bins");
    write(&dir.join("x.tmp"), 10);
    assert_eq!(WindowsBins.can_take(&dir.join("x.tmp"), 10), Ok(()));
    let too_big = WindowsBins.can_take(&dir.join("x.tmp"), u64::MAX / 2);
    assert!(
        too_big.as_ref().is_err_and(|e| e.contains("too big")),
        "{too_big:?}"
    );
}

#[test]
fn the_drive_and_its_free_space_are_known() {
    let dir = sandbox("free");
    let (root, free) = recycle::drive_free(&dir).unwrap_or_else(|| unreachable!());
    assert_eq!(root.to_ascii_uppercase(), r"D:\");
    assert!(free > 0);
}

#[test]
fn a_last_check_can_hold_an_item_back() {
    let dir = sandbox("last-check");
    write(&dir.join("goes.tmp"), 1000);
    write(&dir.join("stays.tmp"), 1000);
    let t = scan(&dir);
    let stays = find(&t, "stays.tmp");
    let r = recycle::move_if(
        &t,
        &[stays, find(&t, "goes.tmp")],
        &protected(),
        &WindowsBins,
        &mut |id| {
            if id == stays {
                Err("the other copy is gone".into())
            } else {
                Ok(None)
            }
        },
        &AtomicBool::new(false),
        &mut |_, _| {},
    );
    assert_eq!(
        r.results[0].1,
        Outcome::Skipped("the other copy is gone".into())
    );
    assert!(matches!(r.results[1].1, Outcome::Moved { .. }));
    assert!(dir.join("stays.tmp").exists() && !dir.join("goes.tmp").exists());
}
