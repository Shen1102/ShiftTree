//! Instant Rescan against real folders: the result must be what a full Walk Scan finds.
#![cfg(windows)]

mod common;

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use common::{run, temp_root, write};
use scan_walk::update::{Position, UpdateError, Updated, update};
use scan_walk::{WalkOptions, walk};
use shifttree_core::{EntryKind, SizeKind, Snapshot, Tree};

type Res = Result<(), Box<dyn Error>>;

/// Everything about a Tree except its ids and folders' dates, by path.
fn facts(t: &Tree) -> BTreeMap<PathBuf, String> {
    let mut all = BTreeMap::new();
    let mut stack = vec![t.root()];
    while let Some(e) = stack.pop() {
        stack.extend(t.children(e));
        let folder = t.kind(e) == EntryKind::Folder;
        let what = format!(
            "{} {} {} files={} unreadable={} incomplete={} link={:?} modified={:?}",
            if folder { "folder" } else { "file" },
            t.size(e, SizeKind::OnDisk),
            t.size(e, SizeKind::Logical),
            t.file_count(e),
            t.is_unreadable(e),
            t.is_incomplete(e),
            t.hardlink_primary(e).map(|p| t.path(p)),
            (!folder).then(|| t.modified(e)),
        );
        assert!(all.insert(t.os_path(e), what).is_none(), "listed twice");
    }
    all
}

/// Fails with the first few differences rather than two whole Trees.
fn assert_same(updated: &Tree, root: &Path, when: &str) -> Res {
    let wrong = differences(updated, root)?;
    assert!(wrong.is_empty(), "{when}:\n{}", wrong.join("\n"));
    Ok(())
}

fn differences(updated: &Tree, root: &Path) -> Result<Vec<String>, Box<dyn Error>> {
    let full = walk(root, &WalkOptions::default())?.tree;
    let (a, b) = (facts(updated), facts(&full));
    let mut wrong: Vec<String> = Vec::new();
    for (p, x) in &a {
        if b.get(p) != Some(x) {
            wrong.push(format!("{}: {x}, full scan: {:?}", p.display(), b.get(p)));
        }
    }
    for (p, y) in b.iter().filter(|(p, _)| !a.contains_key(*p)) {
        wrong.push(format!("{}: missing, full scan: {y}", p.display()));
    }
    wrong.truncate(8);
    // The order of children is part of a Tree too.
    let names = |t: &Tree| {
        let of = |e| t.children(e).map(|c| t.name(c).to_owned()).collect();
        let v: Vec<String> = of(t.root());
        v
    };
    if wrong.is_empty() && names(updated) != names(&full) {
        wrong.push(format!("order: {:?}, {:?}", names(updated), names(&full)));
    }
    Ok(wrong)
}

/// NTFS corrects a file's size in its folder only once the file is opened by that name.
/// Opens everything, so that two scans in a row see the same.
fn settle(root: &Path) {
    let mut files = Vec::new();
    everything(root, &mut files, &mut Vec::new());
    for f in files {
        let _ = fs::File::open(f);
    }
}

/// None (and the test is skipped) where the drive keeps no change journal.
fn start(root: &Path) -> Result<Option<(Position, Tree)>, Box<dyn Error>> {
    let Some(at) = Position::now(root) else {
        eprintln!("skipped: this drive has no change journal");
        return Ok(None);
    };
    Ok(Some((at, walk(root, &WalkOptions::default())?.tree)))
}

fn again(old: &Tree, root: &Path, at: &Position) -> Result<Updated, UpdateError> {
    update(old, root, at, &WalkOptions::default())
}

#[test]
fn only_changed_folders_are_read_again() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    for i in 0..30 {
        write(&root.join(format!(r"quiet\{i}\a.bin")), 5000)?;
    }
    write(&root.join(r"busy\old.bin"), 9000)?;
    let Some((at, old)) = start(root)? else {
        return Ok(());
    };
    let r = again(&old, root, &at)?;
    assert_eq!(r.folders, 0, "nothing has changed");
    assert_same(&r.tree, root, "no change")?;

    write(&root.join(r"busy\new.bin"), 70_000)?;
    fs::remove_file(root.join(r"busy\old.bin"))?;
    let r = again(&old, root, &at)?;
    assert_eq!(r.folders, 1);
    assert_same(&r.tree, root, "one folder")
}

#[test]
fn a_folder_that_took_anothers_place_is_read_afresh() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"a\x\one.bin"), 5000)?;
    write(&root.join(r"b\x\deep\two.bin"), 60_000)?;
    let Some((at, old)) = start(root)? else {
        return Ok(());
    };
    fs::remove_dir_all(root.join(r"a\x"))?;
    fs::rename(root.join(r"b\x"), root.join(r"a\x"))?;
    // A change inside the moved folder, and one under a name that is gone again.
    write(&root.join(r"a\x\deep\three.bin"), 8000)?;
    write(&root.join(r"gone\more\four.bin"), 8000)?;
    fs::remove_dir_all(root.join("gone"))?;
    let r = again(&old, root, &at)?;
    assert_same(&r.tree, root, "swapped")
}

#[test]
fn hardlinks_are_counted_once_whichever_name_changes() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"m\file.bin"), 50_000)?;
    write(&root.join(r"n\linked.bin"), 90_000)?;
    write(&root.join(r"z\keep.bin"), 10)?;
    fs::hard_link(root.join(r"n\linked.bin"), root.join(r"z\linked.bin"))?;
    let Some((mut at, mut old)) = start(root)? else {
        return Ok(());
    };
    type Step = fn(&Path) -> std::io::Result<()>;
    let steps: [(&str, Step); 6] = [
        ("a plain file gets a second name", |r| {
            fs::hard_link(r.join(r"m\file.bin"), r.join(r"z\file.bin"))
        }),
        ("the credited name goes", |r| {
            fs::remove_file(r.join(r"m\file.bin"))
        }),
        ("a folder with a linked name moves", |r| {
            fs::rename(r.join("n"), r.join("zz"))
        }),
        ("a third name", |r| {
            fs::hard_link(r.join(r"zz\linked.bin"), r.join(r"m\linked.bin"))
        }),
        ("a linked file grows", |r| {
            fs::write(r.join(r"m\linked.bin"), [9u8; 200_000])?;
            fs::File::open(r.join(r"z\linked.bin"))?;
            fs::File::open(r.join(r"zz\linked.bin")).map(drop)
        }),
        ("another file takes a linked name", |r| {
            fs::write(r.join("t"), [7u8; 30_000])?;
            fs::rename(r.join("t"), r.join(r"z\linked.bin"))
        }),
    ];
    for (what, step) in steps {
        step(root)?;
        let r = again(&old, root, &at)?;
        assert_same(&r.tree, root, what)?;
        // As if it had been saved and opened again: Hardlinks must still be known.
        let mut file = Vec::new();
        Snapshot::write_tree(&r.tree, 1, &mut file)?;
        old = Snapshot::read_from(file.as_slice())?.tree;
        at = r.position;
    }
    Ok(())
}

#[test]
fn folders_that_open_up_or_close_are_noticed() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"locked\in\a.bin"), 20_000)?;
    write(&root.join(r"open\in\b.bin"), 30_000)?;
    let path = |n: &str| root.join(n).display().to_string();
    let deny = |n: &str| run("icacls", &[&path(n), "/deny", "*S-1-1-0:(RD)"]);
    let allow = |n: &str| run("icacls", &[&path(n), "/remove:d", "*S-1-1-0"]);
    deny("locked")?;
    let Some((at, old)) = start(root)? else {
        return allow("locked");
    };
    write(&root.join(r"other\c.bin"), 100)?;
    let still = again(&old, root, &at).map(|r| assert_same(&r.tree, root, "still locked"));
    allow("locked")?;
    deny("open")?;
    let swapped = again(&old, root, &at).map(|r| {
        assert_eq!(r.skipped.len(), 1);
        assert_same(&r.tree, root, "the other one is locked")
    });
    allow("open")?;
    still??;
    swapped?
}

#[test]
fn a_replaced_root_or_an_unknown_journal_needs_a_full_scan() -> Res {
    let dir = temp_root()?;
    let root = dir.path().join("root");
    write(&root.join("a.bin"), 100)?;
    let Some((at, old)) = start(&root)? else {
        return Ok(());
    };
    fs::rename(&root, dir.path().join("was"))?;
    write(&root.join("b.bin"), 100)?;
    assert!(matches!(
        again(&old, &root, &at),
        Err(UpdateError::NeedsFullScan(_))
    ));
    Ok(())
}

/// Small, repeatable random numbers.
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn everything(dir: &Path, files: &mut Vec<PathBuf>, folders: &mut Vec<PathBuf>) {
    let Ok(items) = fs::read_dir(dir) else { return };
    for p in items.flatten().map(|e| e.path()) {
        if p.is_symlink() {
            continue;
        }
        if p.is_dir() {
            everything(&p, files, folders);
            folders.push(p);
        } else {
            files.push(p);
        }
    }
}

/// One random change; ones that make no sense just fail and are ignored.
fn change(root: &Path, rng: &mut Rng, n: usize) {
    let (mut files, mut folders) = (Vec::new(), vec![root.to_path_buf()]);
    everything(root, &mut files, &mut folders);
    files.sort();
    folders.sort();
    let folder = folders[rng.below(folders.len())].clone();
    let file = files.get(rng.below(files.len())).cloned();
    // Few names, so that new things often take the place of old ones.
    let name = format!("n{}", rng.below(6));
    let to = folder.join(&name);
    let size = rng.below(60_000);
    let _ = match (rng.below(10), file) {
        (0 | 1, _) => fs::write(&to, vec![n as u8; size]),
        (2, _) => fs::create_dir_all(to.join(format!("d{}", rng.below(3)))),
        (3, Some(f)) => fs::remove_file(f),
        (4, _) if folder != root => fs::remove_dir_all(folder),
        (5, Some(f)) => fs::rename(f, to),
        (6 | 7, _) => fs::rename(&folders[rng.below(folders.len())], to),
        (8, Some(f)) => fs::hard_link(f, to),
        (_, Some(f)) => fs::write(f, vec![n as u8; size]),
        _ => Ok(()),
    };
}

#[test]
fn after_any_changes_it_matches_a_full_scan() -> Res {
    // More with e.g. UPDATE_SEEDS=200.
    let seeds = std::env::var("UPDATE_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok());
    for seed in 1..=seeds.unwrap_or(12u64) {
        let dir = temp_root()?;
        let root = dir.path();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        for i in 0..60 {
            change(root, &mut rng, i);
        }
        settle(root);
        let Some((mut at, mut old)) = start(root)? else {
            return Ok(());
        };
        for round in 0..12 {
            for i in 0..1 + rng.below(12) {
                change(root, &mut rng, i);
            }
            settle(root);
            let mut r = again(&old, root, &at)?;
            let wrong = differences(&r.tree, root)?;
            if !wrong.is_empty() {
                // On a busy disk NTFS now and then writes a size to the folder late, between
                // our two scans. The same update again tells that from a mistake of ours.
                eprintln!("seed {seed}, round {round}:\n{}", wrong.join("\n"));
                r = again(&old, root, &at)?;
                assert_same(&r.tree, root, "the same update again")?;
            }
            (old, at) = (r.tree, r.position);
        }
    }
    Ok(())
}
