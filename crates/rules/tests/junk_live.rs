//! 3.5 T5: the built-in rules on this computer's own folders (read-only, no admin):
//! `cargo test -p rules --release --test junk_live -- --ignored --nocapture`.
#![cfg(windows)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use rules::{Places, Protected, Risk, RuleSet, Vars, Verdict, suggest};

#[test]
#[ignore = "scans this computer's folders; run in release"]
fn built_in_rules_on_this_computer() {
    let vars = Vars::of_this_computer();
    let rules = RuleSet::builtin(&vars);
    let protected = Protected::new(&Places::of_this_computer(Vec::new()));
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    let folders = [
        home.join(r"AppData\Local"),
        home.join(r"AppData\Roaming"),
        PathBuf::from(r"D:\dev\.cargo"),
    ];
    let mut total: BTreeMap<(String, String), (usize, u64)> = BTreeMap::new();
    for folder in folders.iter().filter(|f| f.is_dir()) {
        let tree = scan_walk::walk(folder, &scan_walk::WalkOptions::default())
            .unwrap_or_else(|e| unreachable!("{e}"))
            .tree;
        let started = std::time::Instant::now();
        let found = suggest(&tree, &rules, &protected);
        let took = started.elapsed();
        println!(
            "{}: {} entries, matched in {took:?}",
            folder.display(),
            tree.len()
        );
        assert!(took < std::time::Duration::from_millis(500));
        for s in &found {
            let deletable = s.command.is_none() && s.risk != Risk::DontTouch;
            if deletable {
                let path = tree.os_path(s.entry);
                let v = protected.check(&path);
                assert!(
                    !matches!(v, Verdict::Forbidden(_)),
                    "{} is {v:?}",
                    path.display()
                );
            }
            let e = total
                .entry((s.rule.clone(), format!("{:?}", s.risk)))
                .or_default();
            e.0 += 1;
            e.1 += s.size;
        }
    }
    let mut rows: Vec<_> = total.into_iter().collect();
    rows.sort_by_key(|(_, (_, size))| std::cmp::Reverse(*size));
    for ((rule, risk), (n, size)) in rows {
        println!(
            "  {rule:<24} {risk:<8} {n:>5} matches {:>9.1} MB",
            size as f64 / 1e6
        );
    }
}
