//! Leftovers on this computer's own system drive (read-only, no admin):
//! `cargo test -p rules --release --test leftovers_live -- --ignored --nocapture`.
#![cfg(windows)]

use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use rules::{Installed, Places, Protected, RuleSet, Vars, leftovers, suggest};

#[test]
#[ignore = "scans the system drive; run in release"]
fn leftovers_on_this_computer() {
    let rules = RuleSet::builtin(&Vars::of_this_computer());
    let protected = Protected::new(&Places::of_this_computer(Vec::new()));
    let started = Instant::now();
    let installed = Installed::of_this_computer();
    println!("installed programs read in {:?}", started.elapsed());
    assert!(!installed.is_empty());
    let tree = scan_walk::walk(Path::new(r"C:\"), &scan_walk::WalkOptions::default())
        .unwrap_or_else(|e| unreachable!("{e}"))
        .tree;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as u32);
    let normal = suggest(&tree, &rules, &protected);
    let started = Instant::now();
    let mut found = leftovers(&tree, &rules, &protected, &installed, &normal, now);
    println!("{} entries, matched in {:?}", tree.len(), started.elapsed());
    found.sort_by_key(|s| std::cmp::Reverse(s.size));
    for s in &found {
        println!(
            "  {:>8.1} MB  {:>5} days  {}",
            s.size as f64 / f64::from(1 << 20),
            s.modified.map_or(0, |m| now.saturating_sub(m) / 86_400),
            tree.path(s.entry)
        );
    }
}
