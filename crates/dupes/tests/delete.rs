//! Which copies may go, which one stays, and the last check before a copy is deleted.
#![cfg(windows)]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use dupes::{DupGroup, Judge, Keep, carry, extra_copies, plan, remap, same_size, verify_copy};
use rules::{Places, Protected, Risk};
use shifttree_core::{EntryId, EntryKind, RawEntry, Tree, TreeBuilder};

const MIB: usize = 1 << 20;

/// A Tree of 5 MiB files at these paths under `Z:\` (a drive that needn't exist), each
/// with its modified time.
fn tree(files: &[(&str, u32)]) -> Tree {
    let mut b = TreeBuilder::new("Z:", 1);
    let mut folders = std::collections::HashMap::from([(String::new(), 1u64)]);
    let mut key = 1;
    for (path, modified) in files {
        let mut at = String::new();
        let mut parent = 1;
        let parts: Vec<&str> = path.split('\\').collect();
        for (i, part) in parts.iter().enumerate() {
            at = format!("{at}\\{part}");
            if i + 1 < parts.len()
                && let Some(&k) = folders.get(&at)
            {
                parent = k;
                continue;
            }
            key += 1;
            let file = i + 1 == parts.len();
            b.push(RawEntry {
                key,
                parent,
                name: (*part).into(),
                kind: if file {
                    EntryKind::File
                } else {
                    EntryKind::Folder
                },
                logical: if file { 5 * MIB as u64 } else { 0 },
                on_disk: if file { 5 * MIB as u64 } else { 0 },
                modified: if file { *modified } else { 0 },
                ..RawEntry::default()
            });
            if !file {
                folders.insert(at.clone(), key);
                parent = key;
            }
        }
    }
    b.finish().unwrap_or_else(|e| unreachable!("{e}"))
}

fn id(t: &Tree, path: &str) -> EntryId {
    path.split('\\').fold(t.root(), |at, name| {
        t.child_named(at, name)
            .unwrap_or_else(|| unreachable!("no {path}"))
    })
}

fn group(t: &Tree, paths: &[&str]) -> DupGroup {
    DupGroup {
        size: 5 * MIB as u64,
        files: paths.iter().map(|p| id(t, p)).collect(),
        exact: true,
    }
}

fn protected() -> Protected {
    Protected::new(&Places {
        windows: r"Z:\Windows".into(),
        program_files: vec![r"Z:\Program Files".into()],
        drives: vec!['Z'],
        ..Places::default()
    })
}

/// The paths a keep rule would tick in one group of all these files.
fn ticked(files: &[(&str, u32)], keep: Keep) -> Vec<String> {
    let t = tree(files);
    let paths: Vec<&str> = files.iter().map(|f| f.0).collect();
    let p = protected();
    let mut v: Vec<String> = extra_copies(&mut Judge::new(&t, &p), &group(&t, &paths), keep)
        .into_iter()
        .map(|e| t.path(e)[3..].to_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn each_keep_rule_ticks_all_but_the_copy_it_keeps() {
    let files = [
        (r"Downloads\film.mkv", 100),
        (r"Videos\Holiday\film.mkv", 300),
        (r"Videos\film.mkv", 200),
    ];
    let (d, h, v) = (files[0].0, files[1].0, files[2].0);
    assert_eq!(ticked(&files, Keep::Oldest), [h, v]);
    assert_eq!(ticked(&files, Keep::Newest), [d, v]);
    assert_eq!(ticked(&files, Keep::ShortestPath), [d, h]);
    // Not the one in Downloads, then the oldest.
    assert_eq!(ticked(&files, Keep::OutsideDownloads), [d, h]);
}

#[test]
fn copying_keeps_the_modified_time_so_a_tie_keeps_the_one_outside_downloads() {
    let files = [
        (r"Downloads\a.iso", 7),
        (r"Long folder name\Disks\a.iso", 7),
    ];
    assert_eq!(ticked(&files, Keep::Oldest), [files[0].0]);
    assert_eq!(ticked(&files, Keep::Newest), [files[0].0]);
}

#[test]
fn copies_something_may_need_are_never_ticked_nor_counted_as_the_one_kept() {
    // The only ordinary copy stays, though others exist where apps keep their own.
    for other in [
        r"site\node_modules\lib\big.bin",
        r"Program Files\App\big.bin",
        r"Windows\big.bin",
        r"game\data\big.bin",
        r"project\assets\big.bin",
    ] {
        let files = [
            (r"mine\big.bin", 5),
            (other, 1),
            (r"game\engine.dll", 1),
            (r"project\.git\HEAD", 1),
        ];
        let t = tree(&files);
        let p = protected();
        let mut j = Judge::new(&t, &p);
        let g = group(&t, &[files[0].0, other]);
        assert!(extra_copies(&mut j, &g, Keep::Oldest).is_empty(), "{other}");
        let (risk, why) = j.risk(id(&t, other));
        assert_ne!(risk, Risk::Safe, "{other}");
        assert!(why.is_some(), "{other}");
        assert_eq!(j.risk(id(&t, files[0].0)), (Risk::Safe, None));
    }
    let t = tree(&[(r"Windows\big.bin", 1)]);
    let p = protected();
    let risk = Judge::new(&t, &p).risk(id(&t, r"Windows\big.bin")).0;
    assert_eq!(risk, Risk::DontTouch);
}

#[test]
fn files_in_the_recycle_bin_are_not_copies() {
    let t = tree(&[
        (r"$Recycle.Bin\S-1-5\$R1.iso", 1),
        (r"a.iso", 1),
        (r"sub\b.iso", 1),
    ]);
    let found = same_size(&t, MIB as u64);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0], [id(&t, "a.iso"), id(&t, r"sub\b.iso")]);
}

#[test]
fn a_plan_always_leaves_a_copy_and_takes_only_known_ones() {
    let t = tree(&[("a", 1), ("b", 1), ("c", 1), ("other", 1)]);
    let groups = [group(&t, &["a", "b", "c"])];
    let [a, b, c, other] = ["a", "b", "c", "other"].map(|n| id(&t, n));
    assert_eq!(plan(&groups, &[a, c]), Ok(vec![(a, vec![b]), (c, vec![b])]));
    assert_eq!(plan(&groups, &[a, a]), Ok(vec![(a, vec![b, c])]));
    assert!(plan(&groups, &[a, b, c]).is_err(), "nothing would be left");
    assert!(plan(&groups, &[other]).is_err(), "not a duplicate");
}

#[test]
fn groups_carry_over_to_the_scan_without_the_deleted_copies() {
    let t = tree(&[("a", 1), ("b", 1), ("c", 1), ("x", 1), ("y", 1)]);
    let groups = [group(&t, &["a", "b", "c"]), group(&t, &["x", "y"])];
    let (after, map) = t.without(&[id(&t, "a"), id(&t, "x")]);
    let left = remap(&groups, &map);
    assert_eq!(left.len(), 1, "a single file is no duplicate");
    assert_eq!(left[0].files, [id(&after, "b"), id(&after, "c")]);
}

#[test]
fn groups_are_carried_to_a_later_scan_without_files_that_changed() {
    let old = tree(&[("a", 1), ("b", 1), ("c", 1), ("x", 1), ("y", 1)]);
    let groups = [group(&old, &["a", "b", "c"]), group(&old, &["x", "y"])];
    // `b` was written to since, and `x` is gone.
    let new = tree(&[("y", 1), ("new", 9), ("c", 1), ("b", 2), ("a", 1)]);
    let left = carry(&groups, &old, &new);
    assert_eq!(left.len(), 1);
    let mut kept = [id(&new, "a"), id(&new, "c")];
    kept.sort_unstable();
    assert_eq!(left[0].files, kept);
}

fn sandbox(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("dupes-delete")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    ok(fs::create_dir_all(&dir));
    dir
}

fn ok<T>(r: std::io::Result<T>) -> T {
    r.unwrap_or_else(|e| unreachable!("{e}"))
}

fn content(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 % 251) as u8).collect()
}

static NO: AtomicBool = AtomicBool::new(false);

fn verify(copy: &Path, kept: &[PathBuf]) -> Result<File, String> {
    verify_copy(copy, kept, &NO)
}

#[test]
fn a_copy_is_compared_byte_for_byte_with_one_that_stays() {
    let dir = sandbox("verify");
    let [a, b, c, gone] = ["a", "b", "c", "gone"].map(|n| dir.join(n));
    let same = content(3 * MIB);
    let mut other = same.clone();
    other[1_300_000] ^= 1; // where the quick fingerprint doesn't look
    ok(fs::write(&a, &same));
    ok(fs::write(&b, &same));
    ok(fs::write(&c, &other));
    assert!(verify(&a, std::slice::from_ref(&b)).is_ok());
    assert!(verify(&a, std::slice::from_ref(&c)).is_err(), "differs");
    assert!(verify(&a, std::slice::from_ref(&gone)).is_err(), "gone");
    assert!(verify(&a, &[]).is_err());
    assert!(verify(&a, &[gone, c, b]).is_ok(), "one good one is enough");
    assert!(verify_copy(&a, &[dir.join("b")], &AtomicBool::new(true)).is_err());
}

#[test]
fn the_kept_copy_cannot_be_changed_or_deleted_while_the_other_goes() {
    let dir = sandbox("locked");
    let (a, b) = (dir.join("a"), dir.join("b"));
    ok(fs::write(&a, content(MIB)));
    ok(fs::write(&b, content(MIB)));
    let held = verify(&a, std::slice::from_ref(&b));
    assert!(held.is_ok());
    assert!(fs::remove_file(&b).is_err(), "kept copy is held");
    assert!(File::options().write(true).open(&b).is_err());
    ok(fs::remove_file(&a)); // the copy itself is free to go
    drop(held);
    ok(fs::remove_file(&b));
}

#[test]
fn another_name_of_the_same_file_is_not_a_copy() {
    let dir = sandbox("links");
    let [a, link, b] = ["a", "link", "b"].map(|n| dir.join(n));
    ok(fs::write(&a, content(MIB)));
    ok(fs::hard_link(&a, &link));
    ok(fs::write(&b, content(MIB)));
    assert!(verify(&a, std::slice::from_ref(&link)).is_err());
    assert!(
        verify(&a, std::slice::from_ref(&b)).is_err(),
        "deleting one of its names frees nothing"
    );
    // The same file reached by another spelling of its path.
    let alias = dir.join(".").join("b");
    assert!(verify(&b, &[alias]).is_err());
    // A hardlinked file may be the one that stays.
    assert!(verify(&b, &[link]).is_ok());
}
