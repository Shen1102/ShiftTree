//! 3.3: Cleanup Rules: reading them, and matching them against a scanned Tree.

use std::collections::HashMap;
use std::path::PathBuf;

use rules::{Places, Protected, Risk, RuleSet, Suggestion, Vars, suggest};
use shifttree_core::{EntryKind, RawEntry, Tree, TreeBuilder};

/// A Tree of drive `D:` from file paths (folders are made as needed) and sizes.
/// A path ending in `\` is an empty folder.
fn tree(files: &[(&str, u64)]) -> Tree {
    let mut b = TreeBuilder::new("D:", 1);
    let mut keys: HashMap<String, u64> = HashMap::new();
    let mut next = 2u64;
    for (path, size) in files {
        let mut parent = 1u64;
        let mut so_far = String::new();
        let parts: Vec<&str> = path.split('\\').filter(|p| !p.is_empty()).collect();
        for (i, part) in parts.iter().enumerate() {
            so_far.push('\\');
            so_far.push_str(part);
            let is_file = i + 1 == parts.len() && !path.ends_with('\\');
            if let Some(&k) = keys.get(&so_far) {
                parent = k;
                continue;
            }
            let key = next;
            next += 1;
            keys.insert(so_far.clone(), key);
            b.push(RawEntry {
                key,
                parent,
                name: (*part).into(),
                kind: if is_file {
                    EntryKind::File
                } else {
                    EntryKind::Folder
                },
                on_disk: if is_file { *size } else { 0 },
                logical: if is_file { *size } else { 0 },
                ..RawEntry::default()
            });
            parent = key;
        }
    }
    b.finish().unwrap_or_else(|e| unreachable!("{e}"))
}

fn vars() -> Vars {
    Vars::new([
        ("TEMP", r"D:\Tmp"),
        ("LOCALAPPDATA", r"C:\Users\Shen\AppData\Local"),
        ("APPDATA", r"C:\Users\Shen\AppData\Roaming"),
        ("USERPROFILE", r"C:\Users\Shen"),
        ("PROGRAMDATA", r"C:\ProgramData"),
        ("WINDIR", r"C:\Windows"),
    ])
}

fn protected() -> Protected {
    let p = PathBuf::from;
    Protected::new(&Places {
        windows: p(r"C:\Windows"),
        program_files: vec![p(r"D:\Program Files")],
        program_data: p(r"C:\ProgramData"),
        users: p(r"C:\Users"),
        profiles: vec![p(r"C:\Users\Shen")],
        drives: vec!['C', 'D'],
        ..Places::default()
    })
}

fn rules(text: &str) -> RuleSet {
    RuleSet::parse(text, &vars()).unwrap_or_else(|e| unreachable!("{e}"))
}

/// The suggested paths, with their rule and risk.
fn found(t: &Tree, rs: &RuleSet) -> Vec<(String, String, Risk)> {
    let mut out: Vec<_> = suggest(t, rs, &protected())
        .into_iter()
        .map(|s: Suggestion| (t.path(s.entry), s.rule, s.risk))
        .collect();
    out.sort();
    out
}

fn paths(t: &Tree, rs: &RuleSet) -> Vec<String> {
    found(t, rs).into_iter().map(|(p, _, _)| p).collect()
}

const FULL: &str = r#"
[[rule]]
id      = "rust-target"
name    = "Rust build output"
risk    = "safe"
why     = "Rebuilt by cargo on the next build."
kind    = "folder"
match   = "target"
markers = ["../Cargo.toml"]
under   = ["D:\\**"]
command = "cargo clean"
"#;

#[test]
fn t1_a_rule_with_every_field_loads() {
    let rs = rules(FULL);
    assert_eq!(rs.len(), 1);
    let r = rs.get("rust-target").unwrap_or_else(|| unreachable!());
    assert_eq!(r.name, "Rust build output");
    assert_eq!(r.risk, Risk::Safe);
    assert_eq!(r.why, "Rebuilt by cargo on the next build.");
    assert_eq!(r.command.as_deref(), Some("cargo clean"));
}

fn error(text: &str) -> (usize, String) {
    match RuleSet::parse(text, &vars()) {
        Ok(_) => unreachable!("loaded: {text}"),
        Err(e) => (e.line, e.to_string()),
    }
}

#[test]
fn t1_mistakes_are_reported_with_their_line() {
    let ok = "[[rule]]\nid = \"a\"\nname = \"A\"\nrisk = \"safe\"\nwhy = \"w\"\nmatch = \"x\"\n";
    let (line, msg) = error(&format!(
        "{ok}\n[[rule]]\nname = \"B\"\nrisk = \"safe\"\nwhy = \"w\"\nmatch = \"y\"\n"
    ));
    assert!(msg.contains("id"), "{msg}");
    assert!((8..=12).contains(&line), "line {line}: {msg}");

    let (line, msg) = error(&ok.replace("\"safe\"", "\"sfae\""));
    assert_eq!(line, 4, "{msg}");
    assert!(msg.contains("sfae"), "{msg}");

    let (line, msg) = error(&format!("{ok}colour = \"red\"\n"));
    assert_eq!(line, 7, "{msg}");
    assert!(msg.contains("colour"), "{msg}");

    let (line, msg) = error(&format!("{ok}markers = [\"a/../../b\"]\n"));
    assert_eq!(line, 1, "{msg}");
    assert!(msg.contains("\"a\"") && msg.contains(".."), "{msg}");

    let (line, msg) = error(&format!("{ok}under = [\"%NOPE%\\\\x\"]\n"));
    assert_eq!(line, 1, "{msg}");
    assert!(msg.contains("%NOPE%"), "{msg}");
}

const NODE: &str = r#"
[[rule]]
id = "node-modules"
name = "npm packages"
risk = "safe"
why = "Reinstalled by npm install."
kind = "folder"
match = "node_modules"
markers = ["../package.json"]
"#;

#[test]
fn t2_only_the_outer_folder_of_nested_matches_is_suggested() {
    let t = tree(&[
        (r"web\package.json", 1),
        (r"web\node_modules\a\node_modules\b\i.js", 100),
        (r"web\node_modules\a\package.json", 1),
        (r"other\node_modules\x.js", 100),
    ]);
    assert_eq!(paths(&t, &rules(NODE)), [r"D:\web\node_modules"]);
}

#[test]
fn t2_markers_must_be_there() {
    let rust = rules(
        r#"[[rule]]
id = "rust-target"
name = "Rust build output"
risk = "safe"
why = "Rebuilt by cargo."
kind = "folder"
match = "target"
markers = ["../Cargo.toml"]
[[rule]]
id = "cachedir"
name = "Marked caches"
risk = "safe"
why = "Marked as a cache."
kind = "folder"
match = "*"
markers = ["CACHEDIR.TAG"]
"#,
    );
    let t = tree(&[
        (r"app\Cargo.toml", 1),
        (r"app\target\debug\app.exe", 500),
        (r"photos\target\x.jpg", 500),
        (r"tool\.cache\CACHEDIR.TAG", 1),
        (r"tool\.cache\blob", 900),
        (r"tool\target\cachedir.tag", 1),
    ]);
    assert_eq!(
        paths(&t, &rust),
        [r"D:\app\target", r"D:\tool\.cache", r"D:\tool\target"]
    );
}

#[test]
fn t2_under_and_wildcards() {
    let rs = rules(
        r#"[[rule]]
id = "temp"
name = "Temporary files"
risk = "safe"
why = "Temporary."
match = "*"
under = ["%TEMP%"]
[[rule]]
id = "logs"
name = "Old logs"
risk = "caution"
why = "Logs."
kind = "file"
match = "app-??.log"
under = ["D:\\Apps\\**\\logs"]
"#,
    );
    let t = tree(&[
        (r"Tmp\a.tmp", 10),
        (r"Tmp\sub\b.tmp", 10),
        (r"NotTmp\c.tmp", 10),
        (r"Apps\One\logs\app-01.log", 10),
        (r"Apps\Two\deep\logs\APP-02.LOG", 10),
        (r"Apps\Two\deep\logs\app-003.log", 10),
        (r"Apps\logs\app-04.log", 10),
        (r"Other\logs\app-05.log", 10),
    ]);
    assert_eq!(
        paths(&t, &rs),
        [
            r"D:\Apps\One\logs\app-01.log",
            r"D:\Apps\Two\deep\logs\APP-02.LOG",
            r"D:\Apps\logs\app-04.log",
            r"D:\Tmp\a.tmp",
            r"D:\Tmp\sub",
        ]
    );
}

#[test]
fn t3_safe_matches_inside_a_git_repository_need_caution() {
    let t = tree(&[
        (r"repo\.git\HEAD", 1),
        (r"repo\web\package.json", 1),
        (r"repo\web\node_modules\x.js", 100),
        (r"loose\package.json", 1),
        (r"loose\node_modules\x.js", 100),
    ]);
    let s = suggest(&t, &rules(NODE), &protected());
    let of = |p: &str| {
        s.iter()
            .find(|s| t.path(s.entry) == p)
            .unwrap_or_else(|| unreachable!("{p}"))
    };
    let inside = of(r"D:\repo\web\node_modules");
    assert_eq!(inside.risk, Risk::Caution);
    assert!(
        inside.warnings.iter().any(|w| w.contains("git repository")),
        "{:?}",
        inside.warnings
    );
    let outside = of(r"D:\loose\node_modules");
    assert_eq!(outside.risk, Risk::Safe);
    assert!(outside.warnings.is_empty());
}

#[test]
fn t4_protected_paths_win() {
    // A Tree of C: this time, so it can reach into Windows.
    let mut b = TreeBuilder::new("C:", 1);
    let mut k = 2;
    let mut add = |parent: u64, name: &str, size: Option<u64>| {
        k += 1;
        b.push(RawEntry {
            key: k,
            parent,
            name: name.into(),
            kind: if size.is_some() {
                EntryKind::File
            } else {
                EntryKind::Folder
            },
            on_disk: size.unwrap_or(0),
            ..RawEntry::default()
        });
        k
    };
    let win = add(1, "Windows", None);
    let sd = add(win, "SoftwareDistribution", None);
    let dl = add(sd, "Download", None);
    add(dl, "update.cab", Some(1000));
    let wtemp = add(win, "Temp", None);
    add(wtemp, "x.tmp", Some(10));
    let pd = add(1, "ProgramData", None);
    let vendor = add(pd, "Vendor", None);
    add(vendor, "cache.bin", Some(10));
    let cloud = add(1, "Cloud", None);
    add(cloud, "zero.tmp", Some(0));
    add(cloud, "real.tmp", Some(5));
    let t = b.finish().unwrap_or_else(|e| unreachable!("{e}"));

    let rs = rules(
        r#"[[rule]]
id = "windows-temp"
name = "Windows temporary files"
risk = "safe"
why = "Temporary."
match = "*"
under = ["%WINDIR%\\Temp"]
[[rule]]
id = "windows-update"
name = "Windows Update downloads"
risk = "caution"
why = "Downloaded updates."
kind = "folder"
match = "Download"
under = ["%WINDIR%\\SoftwareDistribution"]
command = "Disk Cleanup"
[[rule]]
id = "vendor"
name = "Vendor cache"
risk = "safe"
why = "A cache."
match = "cache.bin"
[[rule]]
id = "tmp"
name = "tmp files"
risk = "safe"
why = "Temporary."
kind = "file"
match = "*.tmp"
under = ["C:\\Cloud"]
"#,
    );
    assert_eq!(
        found(&t, &rs),
        [
            (r"C:\Cloud\real.tmp".into(), "tmp".into(), Risk::Safe),
            (
                r"C:\ProgramData\Vendor\cache.bin".into(),
                "vendor".into(),
                Risk::Caution
            ),
            (
                r"C:\Windows\SoftwareDistribution\Download".into(),
                "windows-update".into(),
                Risk::Caution
            ),
        ]
    );
}

#[test]
fn t5_your_rules_replace_built_in_ones_by_id() {
    let builtin = RuleSet::builtin(&vars());
    assert!(
        builtin
            .get("node-modules")
            .is_some_and(|r| r.risk == Risk::Safe)
    );
    let n = builtin.len();
    let mine = rules(
        r#"[[rule]]
id = "node-modules"
name = "npm packages"
risk = "dont-touch"
why = "I keep these."
kind = "folder"
match = "node_modules"
[[rule]]
id = "my-own"
name = "Mine"
risk = "safe"
why = "Mine."
match = "*.bak"
"#,
    );
    let all = builtin.with_user(mine);
    assert_eq!(all.len(), n + 1);
    assert!(
        all.get("node-modules")
            .is_some_and(|r| r.risk == Risk::DontTouch)
    );
    let t = tree(&[(r"web\package.json", 1), (r"web\node_modules\x.js", 9)]);
    assert_eq!(
        found(&t, &all),
        [(
            r"D:\web\node_modules".into(),
            "node-modules".into(),
            Risk::DontTouch
        )]
    );
}

#[test]
fn t5_a_broken_file_reports_its_line_and_the_built_in_rules_still_work() {
    let (rs, err) =
        RuleSet::builtin(&vars()).with_user_text("[[rule]]\nid = \"x\"\nrisk = 3\n", &vars());
    let err = err.unwrap_or_else(|| unreachable!("no error"));
    assert_eq!(err.line, 3, "{err}");
    let t = tree(&[(r"web\package.json", 1), (r"web\node_modules\x.js", 9)]);
    assert_eq!(paths(&t, &rs), [r"D:\web\node_modules"]);
}

#[test]
fn every_built_in_rule_loads_on_this_computer() {
    #[cfg(windows)]
    {
        let v = Vars::of_this_computer();
        let in_file = include_str!("../rules/builtin.toml")
            .matches("[[rule]]")
            .count();
        assert!(in_file >= 6);
        assert_eq!(RuleSet::builtin(&v).len(), in_file);
    }
}

/// A Tree of drive C: with the given files (same rules as [`tree`]).
fn c_tree(files: &[(&str, u64)]) -> Tree {
    let mut b = TreeBuilder::new("C:", 1);
    let mut keys: HashMap<String, u64> = HashMap::new();
    let mut next = 2u64;
    for (path, size) in files {
        let mut parent = 1u64;
        let mut so_far = String::new();
        let parts: Vec<&str> = path.split('\\').filter(|p| !p.is_empty()).collect();
        for (i, part) in parts.iter().enumerate() {
            so_far.push('\\');
            so_far.push_str(part);
            let is_file = i + 1 == parts.len();
            if let Some(&k) = keys.get(&so_far) {
                parent = k;
                continue;
            }
            let key = next;
            next += 1;
            keys.insert(so_far.clone(), key);
            b.push(RawEntry {
                key,
                parent,
                name: (*part).into(),
                kind: if is_file {
                    EntryKind::File
                } else {
                    EntryKind::Folder
                },
                on_disk: if is_file { *size } else { 0 },
                ..RawEntry::default()
            });
            parent = key;
        }
    }
    b.finish().unwrap_or_else(|e| unreachable!("{e}"))
}

#[test]
fn t3_a_rule_aimed_at_a_place_in_app_data_keeps_its_risk() {
    let vars = Vars::new([
        ("TEMP", r"C:\Users\Shen\AppData\Local\Temp"),
        ("WINDIR", r"C:\Windows"),
    ]);
    let rs = RuleSet::parse(
        &format!(
            "{NODE}{}",
            r#"
[[rule]]
id = "temp"
name = "Temporary files"
risk = "safe"
why = "Temporary."
match = "*"
under = ["%TEMP%"]
[[rule]]
id = "windows-temp"
name = "Windows temporary files"
risk = "safe"
why = "Temporary."
match = "*"
under = ["%WINDIR%\\Temp"]
"#
        ),
        &vars,
    )
    .unwrap_or_else(|e| unreachable!("{e}"));
    let t = c_tree(&[
        (r"Users\Shen\AppData\Local\Temp\a.tmp", 10),
        (r"Users\Shen\AppData\Local\App\package.json", 1),
        (r"Users\Shen\AppData\Local\App\node_modules\x.js", 10),
        (r"Windows\Temp\b.tmp", 10),
    ]);
    assert_eq!(
        found(&t, &rs),
        [
            (
                r"C:\Users\Shen\AppData\Local\App\node_modules".into(),
                "node-modules".into(),
                Risk::Caution
            ),
            (
                r"C:\Users\Shen\AppData\Local\Temp\a.tmp".into(),
                "temp".into(),
                Risk::Safe
            ),
        ]
    );
}

#[test]
fn t4_a_location_starting_with_double_star_is_on_any_drive() {
    let rs = rules(
        r#"[[rule]]
id = "steam-shader-cache"
name = "Steam shader caches"
risk = "safe"
why = "Rebuilt by games."
kind = "folder"
match = "shadercache"
under = ["**\\steamapps"]
"#,
    );
    let d = tree(&[
        (r"SteamLibrary\steamapps\shadercache\1\a.bin", 10),
        (r"Games\deep\Steam\steamapps\shadercache\b.bin", 10),
        (r"Other\steamapps2\shadercache\c.bin", 10),
        (r"Other\steamapps\notshadercache\d.bin", 10),
    ]);
    assert_eq!(
        paths(&d, &rs),
        [
            r"D:\Games\deep\Steam\steamapps\shadercache",
            r"D:\SteamLibrary\steamapps\shadercache"
        ]
    );
    let c = c_tree(&[(r"Program Files (x86)\Steam\steamapps\shadercache\e.bin", 10)]);
    assert_eq!(
        paths(&c, &rs),
        [r"C:\Program Files (x86)\Steam\steamapps\shadercache"]
    );
}
