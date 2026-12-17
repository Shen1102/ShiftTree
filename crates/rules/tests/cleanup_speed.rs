//! 3.3 T6: matching speed on a real scan. Run in release:
//! `cargo test -p rules --release --test cleanup_speed -- --ignored --nocapture`
//! (FOLDER to pick what to scan; default D:\DuitFlow, about 2.8 million entries).
#![cfg(windows)]

use std::collections::BTreeMap;

use rules::{Places, Protected, RuleSet, Vars, suggest};

#[test]
#[ignore = "scans a real folder; run in release"]
fn matching_every_built_in_rule_on_a_real_scan_is_quick() {
    let folder = std::env::var("FOLDER").unwrap_or_else(|_| r"D:\DuitFlow".into());
    let tree = scan_walk::walk(folder.as_ref(), &scan_walk::WalkOptions::default())
        .unwrap_or_else(|e| unreachable!("{e}"))
        .tree;
    let vars = Vars::of_this_computer();
    let rules = RuleSet::builtin(&vars);
    let protected = Protected::new(&Places::of_this_computer(Vec::new()));
    let mut best = std::time::Duration::MAX;
    let mut found = Vec::new();
    for _ in 0..3 {
        let t = std::time::Instant::now();
        found = suggest(&tree, &rules, &protected);
        best = best.min(t.elapsed());
    }
    let mut by_rule: BTreeMap<(String, String), (usize, u64)> = BTreeMap::new();
    for s in &found {
        let e = by_rule
            .entry((s.rule.clone(), format!("{:?}", s.risk)))
            .or_default();
        e.0 += 1;
        e.1 += s.size;
    }
    println!("{} entries, {} rules: {:?}", tree.len(), rules.len(), best);
    for ((rule, risk), (n, size)) in by_rule {
        println!(
            "  {rule:<26} {risk:<8} {n:>6} matches {:>9.1} MB",
            size as f64 / 1e6
        );
    }
    assert!(best < std::time::Duration::from_millis(500), "{best:?}");
}
