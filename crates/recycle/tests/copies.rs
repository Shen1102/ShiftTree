//! Deleting duplicates, for real: tiny files in the build folder on D: go to D:'s
//! Recycle Bin, each only while a copy with the same content stays.
#![cfg(windows)]

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use dupes::{Fingerprints, Options, find, plan, verify_copy};
use recycle::{Bins, Outcome, WindowsBins, move_if};
use rules::{Places, Protected};
use shifttree_core::{EntryId, Tree};

#[test]
fn copies_go_only_while_one_with_the_same_content_stays() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("recycle-copies");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap_or_else(|e| unreachable!("{e}"));
    // An account that never deleted anything here has no Recycle Bin settings yet, and
    // ShiftTree then rightly refuses. GitHub's machines are like that.
    if let Err(why) = WindowsBins.can_take(&dir, 1) {
        eprintln!("skipped: {why}");
        return;
    }
    let write = |name: &str, byte: u8| {
        fs::write(dir.join(name), vec![byte; 4000]).unwrap_or_else(|e| unreachable!("{e}"));
    };
    for name in ["keep.bin", "copy1.bin", "copy2.bin"] {
        write(name, 1);
    }
    write("other-keep.bin", 2);
    write("other-copy.bin", 2);

    let tree: Tree = scan_walk::walk(&dir, &scan_walk::WalkOptions::default())
        .unwrap_or_else(|e| unreachable!("{e}"))
        .tree;
    let no = AtomicBool::new(false);
    let groups = find(
        &tree,
        &Options {
            min_size: 1,
            cancel: &no,
            known: &Fingerprints::default(),
        },
        &mut |_, _| {},
    );
    let id = |name: &str| {
        tree.child_named(tree.root(), name)
            .unwrap_or_else(|| unreachable!("{name}"))
    };
    let ticked = ["copy1.bin", "copy2.bin", "other-copy.bin"].map(id);
    let plan = plan(&groups, &ticked).unwrap_or_else(|e| unreachable!("{e}"));

    // The one that would stay changes after the search, keeping its size.
    write("other-keep.bin", 3);

    let ids: Vec<EntryId> = plan.iter().map(|(e, _)| *e).collect();
    let stay: HashMap<EntryId, Vec<PathBuf>> = plan
        .into_iter()
        .map(|(e, s)| (e, s.into_iter().map(|s| tree.os_path(s)).collect()))
        .collect();
    let report = move_if(
        &tree,
        &ids,
        &Protected::new(&Places::of_this_computer(Vec::new())),
        &WindowsBins,
        &mut |e| verify_copy(&tree.os_path(e), &stay[&e], &no).map(Some),
        &no,
        &mut |_, _| {},
    );
    let outcome = |name: &str| {
        report
            .results
            .iter()
            .find(|(e, _)| *e == id(name))
            .map(|(_, o)| o.clone())
    };
    for name in ["copy1.bin", "copy2.bin"] {
        assert!(
            matches!(outcome(name), Some(Outcome::Moved { .. })),
            "{name}: {:?}",
            outcome(name)
        );
        assert!(!dir.join(name).exists());
    }
    assert!(matches!(
        outcome("other-copy.bin"),
        Some(Outcome::Skipped(_))
    ));
    for name in ["keep.bin", "other-keep.bin", "other-copy.bin"] {
        assert!(dir.join(name).exists(), "{name} stays");
    }
}
