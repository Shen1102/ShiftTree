//! Instant Rescan against real folders: the result must be what a full Walk Scan finds.
#![cfg(windows)]

mod common;

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use common::{run, temp_root, write};
use scan_walk::collect::{Changed, collect};
use scan_walk::update::{
    Position, Refreshed, UpdateError, Updated, apply, refresh, refresh_from, update,
};
use scan_walk::{WalkOptions, walk};
use shifttree_core::{EntryKind, RawEntry, SizeKind, Snapshot, Tree, TreeBuilder};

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

/// The same in two halves, as after a Fast Scan: the admin Scanner collects, the app applies.
fn in_halves(old: &Tree, root: &Path, at: &Position) -> Result<Updated, UpdateError> {
    let opts = WalkOptions::default();
    let at = Position::from_bytes(&at.to_bytes())
        .ok_or_else(|| UpdateError::NeedsFullScan("position".into()))?;
    let sent = collect(root, &at, old.len() / 20, &opts)?.to_bytes();
    let got = Changed::from_bytes(&sent)
        .ok_or_else(|| UpdateError::NeedsFullScan("damaged on the way".into()))?;
    apply(old, root, got, &opts)
}

#[test]
fn in_halves_a_changed_file_has_its_real_size_and_an_unchanged_one_keeps_it() -> Res {
    use std::io::Write;
    let dir = temp_root()?;
    let root = dir.path();
    // A log that some program keeps open: its folder does not know its size yet.
    let mut log = fs::File::create(root.join("quiet.log"))?;
    log.write_all(&[1; 100_000])?;
    let mut busy = fs::File::create(root.join("busy.log"))?;
    let Some(at) = Position::now(root) else {
        return Ok(());
    };
    // What a Fast Scan would have found.
    let mut b = TreeBuilder::new(root.to_string_lossy(), 0);
    for (key, name, size) in [(1, "quiet.log", 100_000), (2, "busy.log", 0)] {
        b.push(RawEntry {
            key,
            name: name.into(),
            logical: size,
            on_disk: if size > 0 { 102_400 } else { 0 },
            ..RawEntry::default()
        });
    }
    let old = b.finish()?;
    busy.write_all(&[2; 200_000])?;
    let r = in_halves(&old, root, &at)?;
    let size = |name: &str| {
        let e = r.tree.child_named(r.tree.root(), name);
        e.map(|e| {
            (
                r.tree.size(e, SizeKind::Logical),
                r.tree.size(e, SizeKind::OnDisk),
            )
        })
    };
    assert_eq!(size("quiet.log"), Some((100_000, 102_400)), "kept");
    let busy_now = size("busy.log").ok_or("busy.log is missing")?;
    assert_eq!(busy_now.0, 200_000, "asked the file itself");
    assert!(busy_now.1 >= 200_000);
    Ok(())
}

/// The app has no admin rights, so whatever it needs must have been collected.
#[test]
fn in_halves_everything_in_a_moved_folder_is_collected() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"a\x\deep\deeper\one.bin"), 5000)?;
    let Some((at, old)) = start(root)? else {
        return Ok(());
    };
    fs::rename(root.join(r"a\x"), root.join("moved"))?;
    write(&root.join(r"moved\deep\two.bin"), 6000)?;
    let got = collect(root, &at, 0, &WalkOptions::default())?;
    assert!(
        got.len() >= 5,
        "root, a, moved, deep, deeper: {}",
        got.len()
    );
    // By now the app could find nothing there itself.
    let expected = facts(&walk(root, &WalkOptions::default())?.tree);
    fs::rename(root.join("moved"), root.join("away"))?;
    let r = apply(&old, root, got, &WalkOptions::default())?;
    assert_eq!(facts(&r.tree), expected);
    Ok(())
}

/// Leaving it out would keep old numbers without a word.
#[test]
fn in_halves_a_changed_folder_that_cannot_be_read_needs_a_full_scan() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"locked\a.bin"), 20_000)?;
    let Some((at, old)) = start(root)? else {
        return Ok(());
    };
    write(&root.join(r"locked\b.bin"), 20_000)?;
    let path = root.join("locked").display().to_string();
    run("icacls", &[&path, "/deny", "*S-1-1-0:(RD)"])?;
    let r = in_halves(&old, root, &at);
    run("icacls", &[&path, "/remove:d", "*S-1-1-0"])?;
    assert!(matches!(r, Err(UpdateError::NeedsFullScan(_))));
    Ok(())
}

#[test]
fn in_halves_compressed_and_tiny_files_use_what_a_full_scan_says() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join("quiet.bin"), 10)?;
    let Some((at, old)) = start(root)? else {
        return Ok(());
    };
    write(&root.join("tiny.txt"), 100)?;
    write(&root.join("zeros.bin"), 1_000_000)?;
    let zeros = root.join("zeros.bin").display().to_string();
    run("compact", &["/c", &zeros])?;
    settle(root);
    assert_same(&in_halves(&old, root, &at)?.tree, root, "compressed")
}

#[test]
fn damaged_collections_are_refused() -> Res {
    let dir = temp_root()?;
    let Some(at) = Position::now(dir.path()) else {
        return Ok(());
    };
    write(&dir.path().join(r"new\a.bin"), 5000)?;
    let bytes = collect(dir.path(), &at, 0, &WalkOptions::default())?.to_bytes();
    assert!(Changed::from_bytes(&bytes).is_some_and(|c| c.len() == 2));
    // It lists every file open on the drive, which after a big build are thousands: cut
    // everywhere near both ends, and here and there between.
    let len = bytes.len();
    let near = |n: &usize| *n < 600 || len - n < 600 || n.is_multiple_of(len / 300 + 1);
    for n in (0..len).filter(near) {
        assert!(Changed::from_bytes(&bytes[..n]).is_none(), "cut at {n}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(Changed::from_bytes(&longer).is_none());
    Ok(())
}

#[test]
fn a_changed_folder_the_tree_never_had_needs_a_full_scan() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"known\missed\a.bin"), 100)?;
    let Some(at) = Position::now(root) else {
        return Ok(());
    };
    let mut b = TreeBuilder::new(root.to_string_lossy(), 0);
    b.push(RawEntry {
        key: 1,
        name: "known".into(),
        kind: EntryKind::Folder,
        ..RawEntry::default()
    });
    let old = b.finish()?;
    write(&root.join(r"known\missed\b.bin"), 100)?;
    assert!(matches!(
        in_halves(&old, root, &at),
        Err(UpdateError::NeedsFullScan(_))
    ));
    Ok(())
}

#[test]
fn an_earlier_position_takes_in_what_came_before_the_scan() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"just\made.bin"), 5000)?;
    let (Some(at), Some(earlier)) = (Position::now(root), Position::earlier(root, 120)) else {
        return Ok(());
    };
    // A scan that missed it, as one reading the disk itself might.
    let missed = TreeBuilder::new(root.to_string_lossy(), 0).finish()?;
    assert_eq!(in_halves(&missed, root, &at)?.tree.len(), 1);
    let r = in_halves(&missed, root, &earlier)?;
    assert_same(&r.tree, root, "caught up")
}

/// NTFS notes each kind of change to a file only once until everyone has closed it, so a
/// second write to a file that something keeps open leaves no word in the journal.
#[test]
fn changes_to_a_file_that_was_open_all_along_are_noticed() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    let file = root.join(r"in\held.bin");
    write(&root.join(r"in\other.bin"), 10)?;
    fs::write(&file, [1; 34_141])?;
    let reader = fs::File::open(&file)?; // e.g. an antivirus
    fs::write(&file, [2; 34_000])?;
    let Some((at, old)) = start(root)? else {
        return Ok(());
    };
    fs::write(&file, [3; 7885])?;
    let r = again(&old, root, &at)?;
    assert_same(&r.tree, root, "still open")?;
    assert_same(&in_halves(&old, root, &at)?.tree, root, "in halves")?;
    drop(reader);
    Ok(())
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
    // An antivirus may still have a file or two open, which then count as changed.
    assert!(r.folders < 10, "nothing has changed, yet {}", r.folders);
    assert_same(&r.tree, root, "no change")?;

    write(&root.join(r"busy\new.bin"), 70_000)?;
    fs::remove_file(root.join(r"busy\old.bin"))?;
    let r = again(&old, root, &at)?;
    assert!((1..10).contains(&r.folders), "{}", r.folders);
    assert_same(&r.tree, root, "one folder")
}

/// Both kinds of refresh; they must agree on whether anything changed.
fn refreshed(old: &Tree, root: &Path, at: &Position) -> Result<Refreshed, Box<dyn Error>> {
    let opts = WalkOptions::default();
    let halves = refresh_from(old, root, collect(root, at, usize::MAX, &opts)?, &opts)?;
    let whole = refresh(old, root, at, &opts)?;
    assert_eq!(
        matches!(halves, Refreshed::Same(_)),
        matches!(whole, Refreshed::Same(_)),
        "the two halves disagree"
    );
    Ok(whole)
}

#[test]
fn a_refresh_says_when_everything_is_still_the_same() -> Res {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"in\held.bin"), 30_000)?;
    write(&root.join(r"in\tiny.bin"), 20)?;
    write(&root.join(r"deep\er\one.bin"), 9000)?;
    fs::hard_link(root.join(r"deep\er\one.bin"), root.join(r"in\link.bin"))?;
    settle(root);
    // Written to and never closed, so it counts as changed each time.
    let mut held = fs::OpenOptions::new()
        .append(true)
        .open(root.join(r"in\held.bin"))?;
    std::io::Write::write_all(&mut held, &[1; 10])?;
    settle(root);
    let Some((at, old)) = start(root)? else {
        return Ok(());
    };
    // Made and gone again.
    write(&root.join(r"in\brief.bin"), 5000)?;
    fs::remove_file(root.join(r"in\brief.bin"))?;
    let Refreshed::Same(at) = refreshed(&old, root, &at)? else {
        return Err("nothing changed".into());
    };
    // What comes later is still found from there.
    write(&root.join(r"deep\later.bin"), 5000)?;
    let Refreshed::Changed(r) = refreshed(&old, root, &at)? else {
        return Err("a file was added".into());
    };
    assert_same(&r.tree, root, "added")
}

#[test]
fn a_refresh_notices_every_kind_of_change() -> Res {
    type Change = fn(&Path) -> std::io::Result<()>;
    let kinds: &[(&str, Change)] = &[
        ("grown", |r| fs::write(r.join(r"a\one.bin"), [5; 20_000])),
        ("deleted", |r| fs::remove_file(r.join(r"a\one.bin"))),
        ("renamed", |r| {
            fs::rename(r.join(r"a\one.bin"), r.join(r"a\won.bin"))
        }),
        ("new folder", |r| fs::create_dir(r.join(r"a\new"))),
        ("folder gone", |r| fs::remove_dir_all(r.join("b"))),
        ("folders swapped", |r| {
            fs::rename(r.join("a"), r.join("c"))?;
            fs::rename(r.join("b"), r.join("a"))?;
            fs::rename(r.join("c"), r.join("b"))
        }),
        // Same name, size and date, but now it is the other file's second name.
        ("now a hardlink", |r| {
            let (one, two) = (r.join(r"a\one.bin"), r.join(r"b\one.bin"));
            fs::remove_file(&two)?;
            fs::hard_link(one, two)
        }),
        ("no longer a hardlink", |r| {
            let two = r.join(r"b\two.bin");
            let made = fs::metadata(&two)?.modified()?;
            let data = fs::read(&two)?;
            fs::remove_file(&two)?;
            fs::write(&two, data)?;
            fs::File::options()
                .write(true)
                .open(&two)?
                .set_modified(made)
        }),
    ];
    for (what, change) in kinds {
        let dir = temp_root()?;
        let root = dir.path();
        write(&root.join(r"a\one.bin"), 9000)?;
        write(&root.join(r"b\one.bin"), 9000)?;
        let made = fs::metadata(root.join(r"a\one.bin"))?.modified()?;
        fs::File::options()
            .write(true)
            .open(root.join(r"b\one.bin"))?
            .set_modified(made)?;
        write(&root.join(r"a\two.bin"), 9000)?;
        fs::hard_link(root.join(r"a\two.bin"), root.join(r"b\two.bin"))?;
        settle(root);
        let Some((at, old)) = start(root)? else {
            return Ok(());
        };
        change(root)?;
        settle(root);
        let Refreshed::Changed(r) = refreshed(&old, root, &at)? else {
            return Err(format!("{what}: not noticed").into());
        };
        assert_same(&r.tree, root, what)?;
    }
    Ok(())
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
    assert_same(&r.tree, root, "swapped")?;
    assert_same(
        &in_halves(&old, root, &at)?.tree,
        root,
        "swapped, in halves",
    )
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
        assert_same(&in_halves(&old, root, &at)?.tree, root, what)?;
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
            let when = format!("seed {seed}, round {round}");
            let halves = in_halves(&old, root, &at)?;
            assert_same(&halves.tree, root, &format!("{when}, in halves"))?;
            let r = again(&old, root, &at)?;
            assert_same(&r.tree, root, &when)?;
            if let Refreshed::Same(_) = refreshed(&old, root, &at)? {
                assert_same(&old, root, &format!("{when}, said to be the same"))?;
            }
            (old, at) = (r.tree, r.position);
        }
    }
    Ok(())
}
