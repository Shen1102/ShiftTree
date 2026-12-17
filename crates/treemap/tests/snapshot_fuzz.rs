//! 3.2: the views over Trees loaded from damaged Snapshots. Whatever the loader
//! accepts, the treemap layout, its encoding, the Types breakdown and the filtered
//! file list must handle without crashing (the loader's own checks are in
//! crates/shifttree-core/tests/snapshot_fuzz.rs).

#[path = "../../shifttree-core/tests/fuzz/mod.rs"]
mod fuzz;

use fuzz::{Rng, body_of, file_of, load_and_check, mutate, seed_files};
use shifttree_core::{EntryKind, SizeKind};
use treemap::{Filter, Group, Options, breakdown, encode, largest, layout};

#[test]
fn views_handle_every_tree_a_damaged_snapshot_loads_as() -> Result<(), String> {
    let seeds: Vec<(Vec<u8>, u16)> = seed_files().iter().map(|(f, _)| body_of(f)).collect();
    let mut rng = Rng::new(11);
    let mut viewed = 0;
    for case in 0..5_000 {
        let (body, version) = &seeds[rng.below(seeds.len())];
        let mut body = body.clone();
        mutate(&mut body, &mut rng);
        let file = file_of(&body, *version);
        let tree = match load_and_check(&file) {
            Ok(Some(t)) => t,
            Ok(None) => continue,
            Err(e) => return Err(format!("case {case}: {e}")),
        };
        viewed += 1;
        let folders: Vec<_> = (0..tree.len() as u32)
            .filter_map(|i| tree.entry(i))
            .filter(|&id| tree.kind(id) == EntryKind::Folder)
            .take(8)
            .collect();
        for root in folders {
            for by in [SizeKind::OnDisk, SizeKind::Logical] {
                let opts = Options {
                    width: 300.0,
                    height: 200.0,
                    by,
                    filter: Some(Filter::group(Group::Programs)),
                    ..Options::default()
                };
                let l = layout(&tree, root, &opts);
                let _ = encode(&tree, &l);
                let b = breakdown(&tree, root, by);
                let sum: u64 = b.groups.iter().map(|g| g.size).sum();
                assert_eq!(
                    sum,
                    tree.size(root, by),
                    "case {case}: the breakdown adds up"
                );
                let _ = largest(&tree, root, by, &Filter::group(Group::Other), 50);
            }
        }
    }
    assert!(viewed > 100, "only {viewed} damaged files loaded");
    Ok(())
}
