//! Folders that uninstalled programs left behind. A wrong guess costs the user more
//! than a missed one, so most of this is about what must not be suggested.

use std::collections::HashMap;
use std::path::PathBuf;

use rules::{Installed, Places, Protected, Risk, RuleSet, Suggestion, Vars, leftovers, suggest};
use shifttree_core::{EntryKind, RawEntry, Tree, TreeBuilder};

const NOW: u32 = 1_790_000_000;
const DAY: u32 = 86_400;
const OLD: u32 = NOW - 400 * DAY;
const PF: &str = r"C:\Program Files";
const L: &str = r"C:\Users\Shen\AppData\Local";
const R: &str = r"C:\Users\Shen\AppData\Roaming";

/// A Tree of `volume` from file paths and when each was last changed; 4 KB each.
fn tree(volume: &str, files: &[(String, u32)]) -> Tree {
    let mut b = TreeBuilder::new(volume, 1);
    let mut keys: HashMap<String, u64> = HashMap::new();
    for (path, modified) in files {
        let rest = path
            .strip_prefix(volume)
            .unwrap_or_else(|| unreachable!("{path}"));
        let parts: Vec<&str> = rest.split('\\').filter(|p| !p.is_empty()).collect();
        let (mut parent, mut so_far) = (1, String::new());
        for (i, part) in parts.iter().enumerate() {
            so_far = format!("{so_far}\\{part}");
            if let Some(&k) = keys.get(&so_far) {
                parent = k;
                continue;
            }
            let file = i + 1 == parts.len();
            let key = keys.len() as u64 + 2;
            keys.insert(so_far.clone(), key);
            b.push(RawEntry {
                key,
                parent,
                name: (*part).into(),
                kind: if file {
                    EntryKind::File
                } else {
                    EntryKind::Folder
                },
                on_disk: if file { 4096 } else { 0 },
                modified: if file { *modified } else { 0 },
                ..RawEntry::default()
            });
            parent = key;
        }
    }
    b.finish().unwrap_or_else(|e| unreachable!("{e}"))
}

fn vars() -> Vars {
    Vars::new([
        ("TEMP", r"C:\Users\Shen\AppData\Local\Temp"),
        ("LOCALAPPDATA", L),
        ("APPDATA", R),
        ("USERPROFILE", r"C:\Users\Shen"),
        ("PROGRAMDATA", r"C:\ProgramData"),
        ("WINDIR", r"C:\Windows"),
        ("SYSTEMDRIVE", r"C:\"),
        ("PROGRAMFILES", PF),
        ("PROGRAMFILES(X86)", r"C:\Program Files (x86)"),
    ])
}

fn protected() -> Protected {
    let p = PathBuf::from;
    Protected::new(&Places {
        windows: p(r"C:\Windows"),
        program_files: vec![p(PF), p(r"C:\Program Files (x86)")],
        program_data: p(r"C:\ProgramData"),
        users: p(r"C:\Users"),
        profiles: vec![p(r"C:\Users\Shen")],
        drives: vec!['C'],
        own: vec![(
            p(&format!(r"{L}\TreeStuff")),
            "ShiftTree's data folder".into(),
        )],
        ..Places::default()
    })
}

fn installed() -> Installed {
    Installed::new(
        [
            "Logitech G HUB",
            "Contoso Ltd.",
            "Paint Studio 2024 (64-bit)",
            "Discord",
        ],
        [
            r#""C:\Program Files\Zed Tools\unins000.exe" /SILENT"#,
            r"C:\Program Files (x86)\Vendor\Deep\App",
        ],
    )
}

fn found_with(files: &[(String, u32)], rules: &RuleSet, installed: &Installed) -> Vec<Suggestion> {
    let t = tree("C:", files);
    let normal = suggest(&t, rules, &protected());
    leftovers(&t, rules, &protected(), installed, &normal, NOW)
}

/// The paths suggested for these files, sorted.
fn paths(files: &[(String, u32)]) -> Vec<String> {
    let t = tree("C:", files);
    let rules = RuleSet::builtin(&vars());
    let normal = suggest(&t, &rules, &protected());
    let mut out: Vec<String> = leftovers(&t, &rules, &protected(), &installed(), &normal, NOW)
        .iter()
        .map(|s| t.path(s.entry))
        .collect();
    out.sort();
    out
}

fn old(path: impl Into<String>) -> (String, u32) {
    (path.into(), OLD)
}

#[test]
fn folders_no_program_owns_are_suggested_with_caution() {
    let files = [
        old(format!(r"{PF}\Gone App\bin\gone.exe")),
        // Part of the program, not something saved with it.
        old(format!(r"{PF}\Gone App\icons\save.png")),
        old(r"C:\ProgramData\Gone App\settings.xml"),
        old(format!(r"{L}\Gone App\data.bin")),
        old(format!(r"{L}\Programs\Other Gone\x.dll")),
        old(format!(r"{R}\Third Gone\x.dat")),
        // Not where programs keep their folders, or where games keep saves.
        old(r"C:\Users\Shen\AppData\LocalLow\Some Game\x.dat"),
        old(r"C:\Users\Shen\Documents\Gone App\thesis.docx"),
        old(r"C:\Gone App\x.dat"),
        // A file, not a folder.
        old(format!(r"{L}\gone.log")),
    ];
    let want = [
        r"C:\Program Files\Gone App",
        r"C:\ProgramData\Gone App",
        r"C:\Users\Shen\AppData\Local\Gone App",
        r"C:\Users\Shen\AppData\Local\Programs\Other Gone",
        r"C:\Users\Shen\AppData\Roaming\Third Gone",
    ];
    assert_eq!(paths(&files), want);
    let s = found_with(&files, &RuleSet::builtin(&vars()), &installed());
    for s in &s {
        assert_eq!((s.rule.as_str(), s.risk), ("app-leftovers", Risk::Caution));
        assert!(s.size >= 4096 && s.modified == Some(OLD));
    }
}

#[test]
fn anything_an_installed_program_may_own_is_left_out() {
    let files = [
        // By name, publisher, part of a name, or a longer name.
        old(format!(r"{L}\Contoso\x.dat")),
        old(format!(r"{R}\discord\x.dat")),
        old(format!(r"{L}\PaintStudio\x.dat")),
        old(format!(r"{L}\DiscordCanary\x.dat")),
        // By where it is installed, at any depth.
        old(format!(r"{PF}\Zed Tools\x.dll")),
        old(r"C:\Program Files (x86)\Vendor\x.dll"),
        // Too short a name to judge.
        old(format!(r"{L}\b1\x.dat")),
    ];
    assert_eq!(paths(&files), Vec::<String>::new());
}

#[test]
fn anything_used_lately_is_left_out() {
    let lately = NOW - 100 * DAY;
    let files = [
        old(format!(r"{L}\Portable\app.exe")),
        (format!(r"{L}\Portable\logs\today.log"), lately),
        // The same program's other folder is in use; so is a renamed copy's.
        old(r"C:\ProgramData\LGHUB\depots\x.bin"),
        old(format!(r"{PF}\LGHUB.old\lghub.exe")),
        (format!(r"{L}\LGHUB\settings.db"), lately),
        // Not known when.
        (format!(r"{L}\Undated\x.bin"), 0),
    ];
    assert_eq!(paths(&files), Vec::<String>::new());
}

#[test]
fn saved_games_and_folders_windows_or_tools_share_are_left_out() {
    let files = [
        old(format!(r"{L}\Pal\Saved\SaveGames\1\Level.dat")),
        old(format!(r"{L}\Mystery Game\Saved\SaveGames\1\Level.dat")),
        old(format!(r"{R}\Farm Game\Saves\Farm_1\Farm_1")),
        old(format!(r"{R}\Souls Game\765\ER0000.sl2")),
        old(format!(r"{L}\Quest Game\slot1.SAV")),
        old(format!(r"{L}\Puzzle Game\savedata.json")),
        old(format!(r"{L}\Racing Game\save_2.dat")),
        old(format!(r"{PF}\dotnet\dotnet.exe")),
        old(format!(r"{PF}\Common Files\x\x.dll")),
        old(format!(r"{PF}\Microsoft Something\x.dll")),
        old(format!(r"{PF}\Windows Photo Thing\x.dll")),
        old(format!(r"{L}\Programs\Common\x.dll")),
        old(format!(r"{L}\NuGet\x.dat")),
        old(format!(r"{L}\TreeStuff\x.dat")),
    ];
    assert_eq!(paths(&files), Vec::<String>::new());
}

#[test]
fn a_folder_another_rule_finds_something_in_is_left_to_that_rule() {
    let rules = RuleSet::builtin(&vars());
    let files = [
        old(format!(r"{L}\pip\Cache\x.whl")),
        old(format!(r"{L}\Gone App\data.bin")),
    ];
    let t = tree("C:", &files);
    let normal = suggest(&t, &rules, &protected());
    assert!(normal.iter().all(|s| s.rule != "app-leftovers"));
    let all = leftovers(&t, &rules, &protected(), &installed(), &normal, NOW);
    assert_eq!(all.len(), 1);
    assert_eq!(t.name(all[0].entry), "Gone App");
}

#[test]
fn without_the_whole_picture_nothing_is_suggested() {
    let files = [old(format!(r"{L}\Gone App\data.bin"))];
    let builtin = RuleSet::builtin(&vars());
    assert_eq!(found_with(&files, &builtin, &installed()).len(), 1);
    // The installed programs could not be read.
    let none = Installed::new([""; 0], [""; 0]);
    assert!(found_with(&files, &builtin, &none).is_empty());
    // Only one folder was scanned, so the program's other folders are not seen.
    let t = tree(L, &files);
    assert!(leftovers(&t, &builtin, &protected(), &installed(), &[], NOW).is_empty());
    // The user turned it off, as with any rule.
    let off = "[[rule]]\nid = \"app-leftovers\"\nname = \"x\"\nrisk = \"dont-touch\"\nwhy = \"y\"\nmatch = \"-\"\n";
    let off = RuleSet::parse(off, &vars()).unwrap_or_else(|e| unreachable!("{e}"));
    assert!(found_with(&files, &builtin.with_user(off), &installed()).is_empty());
}
