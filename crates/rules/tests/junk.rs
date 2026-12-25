//! 3.5: the curated built-in rules. Every rule has an example that matches and a
//! near miss that does not, on a made-up computer.

use std::path::PathBuf;

use rules::{Places, Protected, Risk, RuleSet, Vars, suggest};
use shifttree_core::{EntryKind, RawEntry, Tree, TreeBuilder};

fn vars() -> Vars {
    Vars::new([
        ("TEMP", r"C:\Users\Shen\AppData\Local\Temp"),
        ("LOCALAPPDATA", r"C:\Users\Shen\AppData\Local"),
        ("APPDATA", r"C:\Users\Shen\AppData\Roaming"),
        ("USERPROFILE", r"C:\Users\Shen"),
        ("PROGRAMDATA", r"C:\ProgramData"),
        ("WINDIR", r"C:\Windows"),
        ("SYSTEMDRIVE", r"C:\"),
        ("PROGRAMFILES", r"C:\Program Files"),
        ("PROGRAMFILES(X86)", r"C:\Program Files (x86)"),
    ])
}

fn protected() -> Protected {
    let p = PathBuf::from;
    Protected::new(&Places {
        windows: p(r"C:\Windows"),
        program_files: vec![p(r"C:\Program Files"), p(r"C:\Program Files (x86)")],
        program_data: p(r"C:\ProgramData"),
        users: p(r"C:\Users"),
        profiles: vec![p(r"C:\Users\Shen")],
        drives: vec!['C', 'D'],
        ..Places::default()
    })
}

/// A Tree holding only `path` (a file if `file`, else a folder with one file in it).
fn tree_with(path: &str, file: bool) -> Tree {
    let (drive, rest) = path.split_at(2);
    let mut b = TreeBuilder::new(drive, 1);
    let mut parent = 1;
    let mut parts: Vec<&str> = rest.split('\\').filter(|p| !p.is_empty()).collect();
    if !file {
        parts.push("contents.bin");
    }
    for (i, part) in parts.iter().enumerate() {
        let key = i as u64 + 2;
        let last = i + 1 == parts.len();
        b.push(RawEntry {
            key,
            parent,
            name: (*part).into(),
            kind: if last {
                EntryKind::File
            } else {
                EntryKind::Folder
            },
            on_disk: if last { 4096 } else { 0 },
            ..RawEntry::default()
        });
        parent = key;
    }
    b.finish().unwrap_or_else(|e| unreachable!("{e}"))
}

/// The rule that suggests exactly `path`, if any.
fn rule_for(rs: &RuleSet, path: &str, file: bool) -> Option<(String, Risk)> {
    let t = tree_with(path, file);
    suggest(&t, rs, &protected())
        .into_iter()
        .find(|s| t.path(s.entry).eq_ignore_ascii_case(path))
        .map(|s| (s.rule, s.risk))
}

const L: &str = r"C:\Users\Shen\AppData\Local";
const R: &str = r"C:\Users\Shen\AppData\Roaming";

/// (rule, example that matches, near miss, the example is a file)
fn examples() -> Vec<(&'static str, String, String, bool)> {
    let s = |a: &str| a.to_owned();
    vec![
        (
            "user-temp",
            format!(r"{L}\Temp\setup123"),
            format!(r"{L}\Tempest\x"),
            false,
        ),
        (
            "crash-dumps",
            format!(r"{L}\CrashDumps\app.exe.123.dmp"),
            format!(r"{L}\CrashDumpsOld\a.dmp"),
            true,
        ),
        (
            "error-reports",
            format!(r"{L}\Microsoft\Windows\WER\ReportArchive\AppCrash_1"),
            format!(r"{L}\Microsoft\Windows\WER\Settings"),
            false,
        ),
        (
            "error-reports",
            s(r"C:\ProgramData\Microsoft\Windows\WER\ReportQueue\Kernel_1"),
            s(r"C:\ProgramData\Microsoft\Windows\WER\Temp"),
            false,
        ),
        (
            "directx-shader-cache",
            format!(r"{L}\D3DSCache"),
            format!(r"{L}\Game\D3DSCache"),
            false,
        ),
        (
            "nvidia-shader-cache",
            format!(r"{L}\NVIDIA\DXCache"),
            format!(r"{L}\NVIDIA\Settings"),
            false,
        ),
        (
            "nvidia-shader-cache",
            format!(r"{L}\NVIDIA Corporation\NV_Cache"),
            format!(r"{L}\NVIDIA Corporation\Logs"),
            false,
        ),
        (
            "amd-shader-cache",
            format!(r"{L}\AMD\DxcCache"),
            format!(r"{L}\AMD\CN"),
            false,
        ),
        (
            "inet-cache",
            format!(r"{L}\Microsoft\Windows\INetCache"),
            format!(r"{L}\Microsoft\Windows\INetCookies"),
            false,
        ),
        (
            "thumbnail-cache",
            format!(r"{L}\Microsoft\Windows\Explorer\thumbcache_256.db"),
            format!(r"{L}\Microsoft\Windows\Explorer\iconcache_256.db"),
            true,
        ),
        (
            "chromium-cache",
            format!(r"{L}\Google\Chrome\User Data\Profile 2\Cache"),
            format!(r"{L}\Google\Chrome\User Data\Profile 2\Bookmarks"),
            false,
        ),
        (
            "chromium-cache",
            format!(r"{L}\Microsoft\Edge\User Data\Default\Code Cache"),
            format!(r"{L}\Microsoft\Edge\User Data\Default\Extensions"),
            false,
        ),
        (
            "chromium-cache",
            format!(r"{L}\BraveSoftware\Brave-Browser\User Data\Default\GPUCache"),
            format!(r"{L}\BraveSoftware\Brave-Browser\User Data\Default\History"),
            false,
        ),
        (
            "firefox-cache",
            format!(r"{L}\Mozilla\Firefox\Profiles\ab12.default\cache2"),
            format!(r"{R}\Mozilla\Firefox\Profiles\ab12.default\storage"),
            false,
        ),
        (
            "npm-cache",
            format!(r"{L}\npm-cache"),
            format!(r"{L}\npm"),
            false,
        ),
        (
            "yarn-cache",
            format!(r"{L}\Yarn\Cache"),
            format!(r"{L}\Yarn\Data"),
            false,
        ),
        (
            "pip-cache",
            format!(r"{L}\pip\Cache"),
            format!(r"{L}\pip\Config"),
            false,
        ),
        (
            "go-build-cache",
            format!(r"{L}\go-build"),
            format!(r"{L}\go"),
            false,
        ),
        (
            "vscode-cache",
            format!(r"{R}\Code\CachedExtensionVSIXs"),
            format!(r"{R}\Code\User"),
            false,
        ),
        (
            "cargo-download-cache",
            s(r"D:\dev\.cargo\registry\cache"),
            s(r"D:\dev\.cargo\registry\src"),
            false,
        ),
        (
            "cargo-download-cache",
            s(r"C:\Users\Shen\.cargo\registry\cache"),
            s(r"C:\Users\Shen\.cargo\cache"),
            false,
        ),
        (
            "nuget-packages",
            s(r"C:\Users\Shen\.nuget\packages"),
            s(r"D:\Project\packages"),
            false,
        ),
        (
            "gradle-caches",
            s(r"C:\Users\Shen\.gradle\caches"),
            s(r"C:\Users\Shen\.gradle\wrapper"),
            false,
        ),
        (
            "maven-repository",
            s(r"C:\Users\Shen\.m2\repository"),
            s(r"C:\Users\Shen\.m2\settings"),
            false,
        ),
        (
            "pnpm-store",
            format!(r"{L}\pnpm\store"),
            format!(r"{L}\pnpm\state"),
            false,
        ),
        (
            "chat-app-cache",
            format!(r"{R}\discord\Cache"),
            format!(r"{R}\discord\Local Storage"),
            false,
        ),
        (
            "chat-app-cache",
            format!(r"{R}\Microsoft\Teams\GPUCache"),
            format!(r"{R}\Microsoft\Teams\Backgrounds"),
            false,
        ),
        (
            "steam-shader-cache",
            s(r"D:\SteamLibrary\steamapps\shadercache"),
            s(r"D:\SteamLibrary\steamapps\common"),
            false,
        ),
        (
            "windows-temp",
            s(r"C:\Windows\Temp"),
            s(r"C:\Windows\System32\Temp"),
            false,
        ),
        (
            "windows-update-downloads",
            s(r"C:\Windows\SoftwareDistribution\Download"),
            s(r"C:\Windows\SoftwareDistribution\DataStore"),
            false,
        ),
        (
            "delivery-optimization",
            s(
                r"C:\Windows\ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache",
            ),
            s(
                r"C:\Windows\ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Logs",
            ),
            false,
        ),
        (
            "memory-dump",
            s(r"C:\Windows\MEMORY.DMP"),
            s(r"C:\Windows\System32\MEMORY.DMP"),
            true,
        ),
        (
            "minidumps",
            s(r"C:\Windows\Minidump"),
            s(r"C:\Windows\Logs"),
            false,
        ),
        (
            "live-kernel-reports",
            s(r"C:\Windows\LiveKernelReports"),
            s(r"C:\Windows\Panther"),
            false,
        ),
        (
            "windows-old",
            s(r"C:\Windows.old"),
            s(r"D:\Backup\Windows.old"),
            false,
        ),
        (
            "recycle-bin",
            s(r"D:\$Recycle.Bin"),
            s(r"D:\Recycle"),
            false,
        ),
        (
            "winsxs",
            s(r"C:\Windows\WinSxS"),
            s(r"C:\Windows\System32\WinSxS"),
            false,
        ),
        (
            "installer-cache",
            s(r"C:\Windows\Installer"),
            s(r"D:\Installer"),
            false,
        ),
        (
            "hibernation-file",
            s(r"C:\hiberfil.sys"),
            s(r"C:\Windows\hiberfil.sys"),
            true,
        ),
        (
            "page-file",
            s(r"D:\pagefile.sys"),
            s(r"D:\pagefile.bak"),
            true,
        ),
        (
            "node-modules",
            String::new(),
            format!(r"{L}\node_modules"),
            false,
        ),
    ]
}

#[test]
fn t1_every_rule_loads_explains_itself_and_has_an_example() {
    let rs = RuleSet::builtin(&vars());
    let in_file = include_str!("../rules/builtin.toml")
        .matches("[[rule]]")
        .count();
    assert_eq!(rs.len(), in_file, "a rule did not load");
    let ex = examples();
    for r in rs.iter() {
        assert!(r.why.len() > 20, "{}: why", r.id);
        if r.risk == Risk::DontTouch || r.command.is_some() {
            assert!(
                r.command.is_some()
                    || r.why.contains("Deleting")
                    || r.why.contains("Windows manages"),
                "{}: what instead",
                r.id
            );
        }
        // Tested elsewhere (app-leftovers in tests/leftovers.rs).
        let generic = [
            "node-modules",
            "rust-target",
            "cachedir-tag",
            "app-leftovers",
        ]
        .contains(&r.id.as_str());
        assert!(
            generic || ex.iter().any(|(id, ..)| *id == r.id),
            "{}: no example",
            r.id
        );
    }
}

#[test]
fn t2_each_example_matches_and_each_near_miss_does_not() {
    let rs = RuleSet::builtin(&vars());
    let mut wrong = Vec::new();
    for (id, example, near_miss, file) in examples() {
        if !example.is_empty() {
            let got = rule_for(&rs, &example, file);
            if got.as_ref().map(|(r, _)| r.as_str()) != Some(id) {
                wrong.push(format!("{example}: {got:?}, expected {id}"));
            }
        }
        if let Some(got) = rule_for(&rs, &near_miss, file) {
            wrong.push(format!("near miss {near_miss}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn t3_rules_aimed_into_app_data_stay_safe() {
    let rs = RuleSet::builtin(&vars());
    assert_eq!(
        rule_for(&rs, &format!(r"{L}\Temp\a.tmp"), true),
        Some(("user-temp".into(), Risk::Safe))
    );
    assert_eq!(
        rule_for(&rs, &format!(r"{L}\pip\Cache"), false),
        Some(("pip-cache".into(), Risk::Safe))
    );
    assert_eq!(
        rule_for(
            &rs,
            r"C:\ProgramData\Microsoft\Windows\WER\ReportArchive\x",
            false
        ),
        Some(("error-reports".into(), Risk::Safe))
    );
}
