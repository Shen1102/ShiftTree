//! Cleanup tab: Suggestions grouped by rule, with totals by Risk Level.

use rules::{Risk, RuleSet, Suggestion, Vars, summarize};
use shifttree_core::{EntryKind, RawEntry, Tree, TreeBuilder};

const RULES: &str = r#"
[[rule]]
id = "a"
name = "Rule A"
risk = "safe"
why = "A."
match = "*.a"
[[rule]]
id = "b"
name = "Rule B"
risk = "safe"
why = "B."
match = "*.b"
[[rule]]
id = "tool"
name = "Tool rule"
risk = "caution"
why = "Use the tool."
match = "*.t"
command = "cleanmgr"
[[rule]]
id = "keep"
name = "Keep it"
risk = "dont-touch"
why = "Explains space."
match = "*.k"
"#;

/// A flat tree of files with the given names and sizes (in MiB).
fn tree(files: &[(&str, u64)]) -> Tree {
    let mut b = TreeBuilder::new("D:", 1);
    for (i, (name, size)) in files.iter().enumerate() {
        b.push(RawEntry {
            key: i as u64 + 2,
            parent: 1,
            name: (*name).into(),
            kind: EntryKind::File,
            on_disk: *size * MIB,
            ..RawEntry::default()
        });
    }
    b.finish().unwrap_or_else(|e| unreachable!("{e}"))
}

fn suggestions(t: &Tree, rules: &RuleSet) -> Vec<Suggestion> {
    let protected = rules::Protected::new(&rules::Places::default());
    rules::suggest(t, rules, &protected)
}

#[test]
fn groups_are_by_rule_biggest_first_with_dont_touch_last() {
    let rs = RuleSet::parse(RULES, &Vars::default()).unwrap_or_else(|e| unreachable!("{e}"));
    let t = tree(&[
        ("1.a", 10),
        ("2.a", 30),
        ("1.b", 100),
        ("1.t", 50),
        ("1.k", 1000),
        ("2.k", 5),
        ("x.z", 7),
    ]);
    let s = summarize(&rs, suggestions(&t, &rs), 500, NOW);
    let order: Vec<&str> = s.groups.iter().map(|g| g.rule.as_str()).collect();
    assert_eq!(order, ["b", "tool", "a", "keep"]);
    let a = &s.groups[2];
    assert_eq!(
        (a.name.as_str(), a.risk, a.why.as_str()),
        ("Rule A", Risk::Safe, "A.")
    );
    assert_eq!((a.size, a.count, a.more), (40 * MIB, 2, 0));
    let sizes: Vec<u64> = a.items.iter().map(|i| i.size).collect();
    assert_eq!(sizes, [30 * MIB, 10 * MIB], "items biggest first");
    assert_eq!(s.groups[1].command.as_deref(), Some("cleanmgr"));
    assert_eq!(
        (s.safe, s.caution, s.tools, s.dont_touch),
        (140 * MIB, 0, 50 * MIB, 1005 * MIB)
    );
}

#[test]
fn caution_items_count_apart_from_safe_ones_of_the_same_rule() {
    let rs = RuleSet::parse(RULES, &Vars::default()).unwrap_or_else(|e| unreachable!("{e}"));
    let t = tree(&[("1.a", 10), ("2.a", 30)]);
    let mut list = suggestions(&t, &rs);
    list[0].risk = Risk::Caution; // e.g. inside a git repository
    let s = summarize(&rs, list, 500, NOW);
    assert_eq!(s.safe + s.caution, 40 * MIB);
    assert!(s.safe > 0 && s.caution > 0);
}

#[test]
fn long_groups_are_cut_with_a_count_of_the_rest() {
    let rs = RuleSet::parse(RULES, &Vars::default()).unwrap_or_else(|e| unreachable!("{e}"));
    let names: Vec<String> = (0..12).map(|i| format!("{i}.a")).collect();
    let files: Vec<(&str, u64)> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i as u64 + 1))
        .collect();
    let s = summarize(&rs, suggestions(&tree(&files), &rs), 5, NOW);
    let g = &s.groups[0];
    assert_eq!((g.count, g.items.len(), g.more), (12, 5, 7));
    assert_eq!(
        g.size,
        (1..=12).sum::<u64>() * MIB,
        "the size counts every item"
    );
    assert_eq!(g.items[0].size, 12 * MIB);
}

#[test]
fn nothing_found_is_an_empty_summary() {
    let rs = RuleSet::parse(RULES, &Vars::default()).unwrap_or_else(|e| unreachable!("{e}"));
    let s = summarize(&rs, suggestions(&tree(&[("x.z", 5)]), &rs), 500, NOW);
    assert!(s.groups.is_empty());
    assert_eq!((s.safe, s.caution, s.tools, s.dont_touch), (0, 0, 0, 0));
}

#[test]
fn ticks_become_the_exact_items_to_delete() {
    use rules::{Picks, picked};
    let rs = RuleSet::parse(RULES, &Vars::default()).unwrap_or_else(|e| unreachable!("{e}"));
    let t = tree(&[
        ("1.a", 10),
        ("2.a", 30),
        ("3.a", 20),
        ("1.b", 100),
        ("1.t", 50),
        ("1.k", 1000),
    ]);
    let mut all = suggestions(&t, &rs);
    // 3.a needs care (say it is inside a git repository).
    if let Some(s) = all.iter_mut().find(|s| t.name(s.entry) == "3.a") {
        s.risk = Risk::Caution;
    }
    let all = all;
    let id = |name: &str| {
        all.iter()
            .find(|s| t.name(s.entry) == name)
            .map(|s| s.entry)
            .unwrap_or_else(|| unreachable!())
    };
    let three = id("3.a");
    let names = |p: &Picks| -> Vec<String> {
        picked(&all, p)
            .iter()
            .map(|s| t.name(s.entry).to_owned())
            .collect()
    };

    // Ticking a rule takes its Safe items, biggest first; Caution ones need their own tick.
    assert_eq!(
        names(&Picks {
            rules: vec!["a".into()],
            ..Picks::default()
        }),
        ["2.a", "1.a"]
    );
    assert_eq!(
        names(&Picks {
            rules: vec!["a".into()],
            add: vec![three],
            ..Picks::default()
        }),
        ["2.a", "3.a", "1.a"]
    );
    // Unticking one item of a ticked rule leaves it out.
    assert_eq!(
        names(&Picks {
            rules: vec!["a".into()],
            remove: vec![id("2.a")],
            ..Picks::default()
        }),
        ["1.a"]
    );
    // Tool and Don't Touch items are never deleted by ShiftTree, ticked or not.
    let never = Picks {
        rules: vec!["tool".into(), "keep".into()],
        add: vec![id("1.t"), id("1.k")],
        ..Picks::default()
    };
    assert!(names(&never).is_empty());
    // Single items without their rule; nothing twice.
    assert_eq!(
        names(&Picks {
            rules: vec!["b".into()],
            add: vec![id("1.b"), id("1.a")],
            ..Picks::default()
        }),
        ["1.b", "1.a"]
    );
}

const MIB: u64 = 1 << 20;
const DAY: u32 = 86_400;
const NOW: u32 = 1_800_000_000;

/// Like `tree`, with when each file last changed (days before NOW).
fn aged(files: &[(&str, u64, u32)]) -> Tree {
    let mut b = TreeBuilder::new("D:", 1);
    for (i, (name, size, days)) in files.iter().enumerate() {
        b.push(RawEntry {
            key: i as u64 + 2,
            parent: 1,
            name: (*name).into(),
            kind: EntryKind::File,
            on_disk: *size,
            modified: NOW - days * DAY,
            ..RawEntry::default()
        });
    }
    b.finish().unwrap_or_else(|e| unreachable!("{e}"))
}

#[test]
fn items_untouched_for_longer_rank_higher_than_their_size_alone_would() {
    let rs = RuleSet::parse(RULES, &Vars::default()).unwrap_or_else(|e| unreachable!("{e}"));
    let t = aged(&[
        ("today.a", 100 * MIB, 0),
        ("stale.a", 60 * MIB, 200),
        ("month.a", 40 * MIB, 30),
    ]);
    let s = rules::summarize(&rs, suggestions(&t, &rs), 10, NOW);
    let order: Vec<&str> = s.groups[0].items.iter().map(|i| t.name(i.entry)).collect();
    // 100 MB changed today weighs 25; 60 MB untouched for 200 days, 60; 40 MB a month, 20.
    assert_eq!(order, ["stale.a", "today.a", "month.a"]);
    assert_eq!(s.groups[0].items[0].modified, Some(NOW - 200 * DAY));
}

#[test]
fn items_under_one_mib_are_counted_but_not_listed() {
    let rs = RuleSet::parse(RULES, &Vars::default()).unwrap_or_else(|e| unreachable!("{e}"));
    let t = aged(&[
        ("big.a", 5 * MIB, 10),
        ("tiny1.a", 4096, 10),
        ("tiny2.a", 8192, 10),
    ]);
    let s = rules::summarize(&rs, suggestions(&t, &rs), 10, NOW);
    let g = &s.groups[0];
    assert_eq!(
        g.items.iter().map(|i| t.name(i.entry)).collect::<Vec<_>>(),
        ["big.a"]
    );
    assert_eq!((g.count, g.more, g.size), (3, 2, 5 * MIB + 4096 + 8192));
    assert_eq!(s.safe, 5 * MIB + 4096 + 8192);
}
