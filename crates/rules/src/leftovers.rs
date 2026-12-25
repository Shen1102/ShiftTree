//! Leftovers of uninstalled programs: folders where programs keep their things that no
//! installed program seems to own.
//!
//! Windows does not record who made a folder, so this goes by names and dates, and any
//! doubt means no Suggestion. A folder is suggested only when no installed program's
//! name, publisher or location points to it, nothing in it (or in a folder of the same
//! name elsewhere) changed for [`UNUSED_FOR`], and nothing in it looks like saved games.

use std::collections::HashSet;

use shifttree_core::{EntryId, EntryKind, SizeKind, Tree};

use crate::cleanup::{Glob, Risk, RuleSet, Suggestion};
use crate::protected::{Key, Protected, Verdict, key_of};

const UNUSED_FOR: u32 = 180 * 86_400;

/// Folders of Windows, or shared by many programs. Compared as [`plain`] text.
const SHARED: [&str; 38] = [
    "amd",
    "chocolatey",
    "comms",
    "commonfiles",
    "common",
    "connecteddevicesplatform",
    "crashdumps",
    "d3dscache",
    "desktop",
    "documents",
    "dotnet",
    "elevateddiagnostics",
    "gnupg",
    "intel",
    "java",
    "modifiablewindowsapps",
    "msbuild",
    "npm",
    "npmcache",
    "nuget",
    "nvidia",
    "nvidiacorporation",
    "packagecache",
    "packages",
    "placeholdertilelogofolder",
    "programs",
    "publishers",
    "pypa",
    "referenceassemblies",
    "scoop",
    "softwaredistribution",
    "startmenu",
    "templates",
    "usoprivate",
    "usoshared",
    "vcpkg",
    "virtualstore",
    "yarn",
];
const SHARED_STARTS: [&str; 4] = ["microsoft", "windows", "regid", "shifttree"];

/// Endings of saved-game files.
const SAVES: [&str; 5] = ["sav", "save", "savegame", "sl2", "ess"];

/// Files that come with a program, such as the picture on its Save button.
const PROGRAM_PARTS: [&str; 16] = [
    "css", "dll", "exe", "gif", "h", "htm", "html", "ico", "js", "m", "p", "png", "py", "pyc",
    "qml", "svg",
];

/// Letters and digits only, in lower case: `Paint-Studio 2` is `paintstudio2`.
fn plain(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// What is known of the programs installed on this computer.
#[derive(Debug, Clone, Default)]
pub struct Installed {
    names: HashSet<String>,
    /// Lower case; may have quotes and arguments, as in an uninstall command.
    paths: Vec<String>,
}

impl Installed {
    /// From names (programs, publishers, services) and the paths or commands Windows
    /// has for them.
    pub fn new<N: AsRef<str>, P: AsRef<str>>(
        names: impl IntoIterator<Item = N>,
        paths: impl IntoIterator<Item = P>,
    ) -> Self {
        let mut out = Installed::default();
        for p in paths {
            let p = p.as_ref().replace('/', "\\").to_lowercase();
            // The program's own folders often go by the name it is installed under.
            for part in p.rsplit('\\').take(3) {
                out.add_name(part.split(".exe").next().unwrap_or(part));
            }
            if !p.is_empty() {
                out.paths.push(p);
            }
        }
        for n in names {
            out.add_name(n.as_ref());
        }
        out
    }

    fn add_name(&mut self, name: &str) {
        let words = name.split(|c: char| !c.is_alphanumeric());
        for n in words.chain([name]).map(plain) {
            if n.chars().count() >= 3 {
                self.names.insert(n);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Whether a folder of this name could be one of these programs'. Errs towards yes.
    fn may_own_name(&self, name: &str) -> bool {
        let len = name.chars().count();
        // Three letters or fewer fit too much to tell.
        len < 4
            || self.names.contains(name)
            || self
                .names
                .iter()
                .any(|n| n.contains(name) || (n.chars().count() >= 5 && name.contains(n.as_str())))
    }

    /// Whether anything of a program is in the folder at `path` (lower case).
    fn is_in(&self, path: &str) -> bool {
        self.paths.iter().any(|p| {
            p.match_indices(path).any(|(at, _)| {
                matches!(
                    p[at + path.len()..].chars().next(),
                    None | Some('\\' | '"' | ';' | ',')
                )
            })
        })
    }

    /// What Windows lists on this computer: installed programs and Store apps,
    /// services, Start menu entries, and folders on the PATH. Empty if the list of
    /// installed programs could not be read.
    #[cfg(windows)]
    pub fn of_this_computer() -> Self {
        use winreg::RegKey;
        use winreg::enums::{
            HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
        };
        let mut names: Vec<String> = Vec::new();
        let mut paths: Vec<String> = Vec::new();
        let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
        let user = RegKey::predef(HKEY_CURRENT_USER);
        // Calls `f` with each key under `path`; false if they could not all be read.
        let each = |root: &RegKey, path: &str, view: u32, f: &mut dyn FnMut(String, &RegKey)| {
            let Ok(key) = root.open_subkey_with_flags(path, KEY_READ | view) else {
                return false;
            };
            let mut all = true;
            for name in key.enum_keys() {
                let Ok(name) = name else {
                    all = false;
                    continue;
                };
                match key.open_subkey_with_flags(&name, KEY_READ | view) {
                    Ok(k) => f(name, &k),
                    Err(_) => all = false,
                }
            }
            all
        };
        let text = |k: &RegKey, value: &str| k.get_value::<String, _>(value).unwrap_or_default();

        const PROGRAMS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
        let mut program = |id: String, k: &RegKey| {
            names.extend([id, text(k, "DisplayName"), text(k, "Publisher")]);
            for v in [
                "InstallLocation",
                "UninstallString",
                "DisplayIcon",
                "InstallSource",
            ] {
                paths.push(text(k, v));
            }
        };
        let read = each(&machine, PROGRAMS, KEY_WOW64_64KEY, &mut program)
            && each(&machine, PROGRAMS, KEY_WOW64_32KEY, &mut program);
        if !read {
            return Self::default();
        }
        // An account may have none of its own.
        each(&user, PROGRAMS, 0, &mut program);

        each(
            &machine,
            r"SYSTEM\CurrentControlSet\Services",
            0,
            &mut |id, k| {
                names.push(id);
                paths.push(text(k, "ImagePath"));
            },
        );
        for root in [&machine, &user] {
            each(
                root,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths",
                0,
                &mut |id, k| {
                    names.push(id.trim_end_matches(".exe").to_owned());
                    paths.push(text(k, ""));
                },
            );
        }

        let vars = crate::Vars::of_this_computer();
        if let Some(local) = vars.get("LOCALAPPDATA") {
            for app in std::fs::read_dir(local.join("Packages"))
                .into_iter()
                .flatten()
                .flatten()
            {
                names.push(app.file_name().to_string_lossy().into_owned());
            }
        }
        for place in ["APPDATA", "PROGRAMDATA"] {
            if let Some(p) = vars.get(place) {
                shortcuts(&p.join(r"Microsoft\Windows\Start Menu"), 6, &mut names);
            }
        }
        if let Some(path) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&path).map(|p| p.to_string_lossy().into_owned()));
        }
        for p in &mut paths {
            *p = expand(p);
        }
        Self::new(names, paths)
    }
}

/// Adds the names of the shortcuts and folders in a Start menu folder.
#[cfg(windows)]
fn shortcuts(folder: &std::path::Path, depth: u32, names: &mut Vec<String>) {
    for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = e.path();
        if let Some(name) = path.file_stem() {
            names.push(name.to_string_lossy().into_owned());
        }
        if depth > 0 && e.file_type().is_ok_and(|t| t.is_dir()) {
            shortcuts(&path, depth - 1, names);
        }
    }
}

/// `%ProgramFiles%\App` with its variables filled in; unknown ones stay.
#[cfg(windows)]
fn expand(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else { break };
        match std::env::var(&after[..end]) {
            Ok(v) => {
                out.push_str(&rest[..start]);
                out.push_str(&v);
                rest = &after[end + 1..];
            }
            Err(_) => {
                out.push_str(&rest[..=start]);
                rest = after;
            }
        }
    }
    out + rest
}

/// The folders under the places of the rules marked `unowned` that installed programs
/// seem to have left behind. `found` is what [`crate::suggest`] found: a folder with
/// any of that in it is left to those rules. Needs a Scan of the whole Volume, since a
/// program still in use may show only in another place.
pub fn leftovers(
    tree: &Tree,
    rules: &RuleSet,
    protected: &Protected,
    installed: &Installed,
    found: &[Suggestion],
    now: u32,
) -> Vec<Suggestion> {
    let root = key_of(&format!("{}\\", tree.volume()), &[]).filter(|k| k.len() == 1);
    let (Some(root), false) = (root, installed.is_empty()) else {
        return Vec::new();
    };
    let mut taken: HashSet<EntryId> = HashSet::new();
    for s in found {
        let mut at = Some(s.entry);
        while let Some(e) = at.filter(|&e| taken.insert(e)) {
            at = tree.parent(e);
        }
    }
    let lately = |e: EntryId| {
        tree.modified(e)
            .is_none_or(|m| now.saturating_sub(m) < UNUSED_FOR)
    };

    let mut out = Vec::new();
    for rule in rules.iter().filter(|r| r.unowned) {
        let places: Vec<(Key, EntryId)> = rule
            .under
            .iter()
            .filter_map(|u| folder_at(tree, &root, u))
            .collect();
        let folders = || {
            places.iter().flat_map(|(key, place)| {
                tree.children(*place)
                    .filter(|&c| tree.kind(c) == EntryKind::Folder)
                    .map(move |c| (key, c))
            })
        };
        // A name in use in one place is in use in all of them.
        let in_use = Installed {
            names: folders()
                .filter(|&(_, c)| lately(c))
                .map(|(_, c)| plain(tree.name(c)))
                .filter(|n| n.chars().count() >= 4)
                .collect(),
            paths: Vec::new(),
        };
        for (place, folder) in folders() {
            let name = plain(tree.name(folder));
            let size = tree.size(folder, SizeKind::OnDisk);
            if size == 0
                || lately(folder)
                || taken.contains(&folder)
                || tree.is_incomplete(folder)
                || SHARED.contains(&name.as_str())
                || SHARED_STARTS.iter().any(|s| name.starts_with(s))
                || installed.may_own_name(&name)
                || in_use.may_own_name(&name)
            {
                continue;
            }
            let mut key = place.clone();
            key.push(tree.name(folder).to_lowercase());
            if installed.is_in(&key.join("\\"))
                || matches!(protected.verdict_of(&key), Verdict::Forbidden(_))
                || has_saved_games(tree, folder)
            {
                continue;
            }
            out.push(Suggestion {
                entry: folder,
                rule: rule.id.clone(),
                risk: rule.risk.max(Risk::Caution),
                why: rule.why.clone(),
                command: rule.command.clone(),
                warnings: Vec::new(),
                size,
                modified: tree.modified(folder),
            });
        }
    }
    out
}

/// The folder a location names, if it is in the Tree and has no wildcards.
fn folder_at(tree: &Tree, root: &Key, location: &[Glob]) -> Option<(Key, EntryId)> {
    let mut key: Key = Vec::new();
    for part in location {
        let Glob::Exact(name) = part else { return None };
        key.push(name.clone());
    }
    let inside = key.strip_prefix(root.as_slice())?;
    let folder = inside
        .iter()
        .try_fold(tree.root(), |at, name| tree.child_named(at, name))?;
    Some((key, folder))
}

fn has_saved_games(tree: &Tree, folder: EntryId) -> bool {
    let mut stack: Vec<EntryId> = tree.children(folder).collect();
    while let Some(e) = stack.pop() {
        let name = tree.name(e).to_lowercase();
        let ext = match tree.kind(e) {
            EntryKind::File => name.rsplit_once('.').map_or("", |(_, ext)| ext),
            EntryKind::Folder => "",
        };
        let named =
            name.starts_with("save") || name.contains("savegame") || name.contains("savedata");
        if SAVES.contains(&ext) || (named && !PROGRAM_PARTS.contains(&ext)) {
            return true;
        }
        stack.extend(tree.children(e));
    }
    false
}
