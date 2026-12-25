//! 3.2: the Snapshot loader against damaged files. Files that once failed live in
//! tests/fuzz-cases/*.case (not .snap, which git ignores) and are re-checked every run. T1 seeds round-trip, T2 hand-made
//! damage is refused, T3 20,000 random damages pass every check, T4 (ignored) a long
//! run: `FUZZ_CASES=2000000 cargo test -p shifttree-core --release --test snapshot_fuzz -- --ignored`.

mod fuzz;

use fuzz::{Rng, body_of, check_tree, file_of, load_and_check, mutate, seed_files, seed_trees};
use shifttree_core::{Snapshot, SnapshotError};

/// Where each column of a body starts (see src/snapshot.rs).
struct Offsets {
    n: usize,
    n_at: usize,
    kinds: usize,
    parent: usize,
    on_disk: usize,
    hardlinks: usize,
    order: Option<usize>,
}

fn u32_at(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
}

fn offsets(body: &[u8], version: u16) -> Offsets {
    let mut at = 8;
    at += 4 + u32_at(body, at); // volume
    let n_at = at;
    let n = u32_at(body, at);
    at += 4;
    at += 4 + u32_at(body, at); // names
    at += 4 * n; // name lengths
    let kinds = at;
    at += n;
    let parent = at;
    at += 4 * n + 8 * n; // parents, logical
    let on_disk = at;
    at += 8 * n + 8 * n; // on disk, files
    let hardlinks = at;
    at += 4 + 8 * u32_at(body, at);
    if version >= 2 {
        let k = u32_at(body, at);
        at += 4;
        for _ in 0..k {
            at += 8 + 2 * u32_at(body, at + 4);
        }
    }
    Offsets {
        n,
        n_at,
        kinds,
        parent,
        on_disk,
        hardlinks,
        order: (version >= 3).then_some(at),
    }
}

fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// The first seed (nested folders, Hardlinks, exact name) as a body, version 6: its
/// plain columns are easy to damage by hand, and all versions share the checks.
fn first() -> (Vec<u8>, Offsets) {
    let (file, _) = &seed_files()[1];
    let (body, version) = body_of(file);
    assert_eq!(version, 6);
    let o = offsets(&body, version);
    (body, o)
}

fn refused(body: &[u8], version: u16) -> bool {
    matches!(
        Snapshot::read_from(file_of(body, version).as_slice()),
        Err(SnapshotError::Corrupt(_))
    )
}

#[test]
fn every_seed_loads_as_saved() {
    let seeds = seed_files();
    assert!(seeds.len() >= 9, "{} seeds", seeds.len());
    for (i, (file, tree)) in seeds.iter().enumerate() {
        let loaded = load_and_check(file).unwrap_or_else(|e| unreachable!("seed {i}: {e}"));
        let loaded = loaded.unwrap_or_else(|| unreachable!("seed {i} was refused"));
        assert_eq!(loaded.len(), tree.len(), "seed {i}");
        for id in 0..tree.len() as u32 {
            let (a, b) = (loaded.entry(id), tree.entry(id));
            let (Some(a), Some(b)) = (a, b) else {
                unreachable!("seed {i} entry {id}")
            };
            assert_eq!(loaded.path(a), tree.path(b), "seed {i}");
        }
    }
    for t in seed_trees() {
        assert_eq!(check_tree(&t), Ok(()));
    }
}

#[test]
fn a_parent_loop_is_refused() {
    let (body, o) = first();
    let tree = &seed_files()[0].1;
    let index = |name: &str| {
        (0..tree.len() as u32)
            .find(|&i| tree.entry(i).is_some_and(|e| tree.name(e) == name))
            .unwrap_or_else(|| unreachable!("no {name}")) as usize
    };
    // Two childless files in different folders become folders of exactly equal size,
    // each the other's parent: every other check passes, only "reachable from the
    // root" can catch it. Version 2 (no stored child order), so the loop is all there is.
    let (a, b) = (index("a.pak"), index("e.pdf"));
    let order = o.order.unwrap_or(body.len());
    let mut v2 = body[..order].to_vec();
    let logical = o.parent + 4 * o.n;
    let files = o.on_disk + 8 * o.n;
    v2[o.kinds + a] |= 0x80;
    v2[o.kinds + b] |= 0x80;
    for col in [logical, o.on_disk, files] {
        let from: [u8; 8] = v2[col + 8 * a..col + 8 * (a + 1)]
            .try_into()
            .unwrap_or_default();
        v2[col + 8 * b..col + 8 * (b + 1)].copy_from_slice(&from);
    }
    put_u32(&mut v2, o.parent + 4 * a, b as u32);
    put_u32(&mut v2, o.parent + 4 * b, a as u32);
    assert!(
        matches!(
            Snapshot::read_from(file_of(&v2, 2).as_slice()),
            Err(SnapshotError::Corrupt("entries not connected to the root"))
        ),
        "{:?}",
        Snapshot::read_from(file_of(&v2, 2).as_slice()).err()
    );
}

#[test]
fn a_repeated_or_missing_entry_in_the_child_order_is_refused() {
    let (body, o) = first();
    let order = o
        .order
        .unwrap_or_else(|| unreachable!("version 6 has an order"));
    let mut repeated = body.clone();
    let first_child = u32_at(&body, order) as u32;
    put_u32(&mut repeated, order + 4, first_child);
    assert!(refused(&repeated, 6));
    let mut missing = body.clone();
    put_u32(&mut missing, order + 4, 0);
    assert!(refused(&missing, 6));
}

#[test]
fn a_hardlink_pointing_outside_the_tree_is_refused() {
    let (mut body, o) = first();
    assert!(u32_at(&body, o.hardlinks) > 0, "the seed has a hardlink");
    put_u32(&mut body, o.hardlinks + 8, (o.n + 5) as u32);
    assert!(refused(&body, 6));
}

#[test]
fn a_huge_entry_count_in_a_tiny_file_is_refused_quickly() {
    let (mut body, o) = first();
    put_u32(&mut body, o.n_at, 0x7FFF_FFFE);
    let started = std::time::Instant::now();
    assert!(refused(&body, 6));
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
}

#[test]
fn a_file_with_children_is_refused() {
    let (mut body, o) = first();
    // Entry 1 is the folder "games", which holds files.
    body[o.kinds + 1] &= !0x80;
    assert!(refused(&body, 6));
}

#[test]
fn children_bigger_than_their_folder_are_refused() {
    let (mut body, o) = first();
    // Entry 2 is a file inside "games": make it far bigger than "games".
    body[o.on_disk + 8 * 2..o.on_disk + 8 * 3].copy_from_slice(&(u64::MAX / 2).to_le_bytes());
    assert!(refused(&body, 6));
}

#[test]
fn a_body_far_bigger_than_its_compressed_size_is_refused_early() {
    // 512 MiB of zeros after a valid body compresses to a few KiB: a "zip bomb".
    let (mut body, _) = first();
    body.resize(body.len() + (512 << 20), 0);
    let file = file_of(&body, 6);
    assert!(file.len() < 1 << 20, "{} bytes", file.len());
    let started = std::time::Instant::now();
    let r = Snapshot::read_from(file.as_slice());
    assert!(matches!(r, Err(SnapshotError::Corrupt(_))), "{r:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_millis(500),
        "took {:?}: it decompressed everything first",
        started.elapsed()
    );
}

fn run(cases: u64, seed: u64) -> Result<(), String> {
    let seeds: Vec<(Vec<u8>, u16)> = seed_files().iter().map(|(f, _)| body_of(f)).collect();
    let mut rng = Rng::new(seed);
    let (mut loaded, mut refused) = (0u64, 0u64);
    for case in 0..cases {
        let (body, version) = &seeds[rng.below(seeds.len())];
        let mut body = body.clone();
        mutate(&mut body, &mut rng);
        let version = if rng.below(8) == 0 {
            1 + rng.below(7) as u16
        } else {
            *version
        };
        let file = file_of(&body, version);
        match load_and_check(&file) {
            Ok(Some(_)) => loaded += 1,
            Ok(None) => refused += 1,
            Err(e) => {
                let path = format!(
                    "{}/tests/fuzz-cases/found-{seed}-{case}.case",
                    env!("CARGO_MANIFEST_DIR")
                );
                let _ = std::fs::write(&path, &file);
                return Err(format!("case {case} (seed {seed}): {e}; saved to {path}"));
            }
        }
    }
    println!("{cases} cases: {loaded} loaded and passed the checks, {refused} refused");
    Ok(())
}

#[test]
fn twenty_thousand_damaged_files_never_crash_or_load_broken() -> Result<(), String> {
    run(20_000, 1)
}

#[test]
fn files_that_once_failed_stay_fixed() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fuzz-cases");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if let Ok(file) = std::fs::read(e.path()) {
            assert!(load_and_check(&file).is_ok(), "{}", e.path().display());
        }
    }
}

#[test]
#[ignore = "long run; set FUZZ_CASES and FUZZ_SEED"]
fn long_fuzz_run() -> Result<(), String> {
    let cases = std::env::var("FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2_000_000);
    let seed = std::env::var("FUZZ_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(7);
    run(cases, seed)
}
