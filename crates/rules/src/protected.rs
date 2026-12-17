//! Protected Paths (feature 3.6): what a delete must never touch, or only with care.
//!
//! [`Protected::verdict`] judges a path by name alone: every spelling of a path
//! (case, `/`, `\\?\`, `.` and `..`, trailing dots and spaces, `::$DATA`-style stream
//! names, `\\localhost\C$`) gives the same answer. [`Protected::check`] also asks the
//! filesystem, expanding short 8.3 names and following junctions and symbolic links.

use std::path::{Path, PathBuf};

/// How safe deleting a path is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    /// Allowed after a warning: the reason.
    Caution(String),
    /// Never: the reason.
    Forbidden(String),
}

impl Verdict {
    fn strictness(&self) -> u8 {
        match self {
            Verdict::Allowed => 0,
            Verdict::Caution(_) => 1,
            Verdict::Forbidden(_) => 2,
        }
    }

    fn stricter(self, other: Verdict) -> Verdict {
        if other.strictness() > self.strictness() {
            other
        } else {
            self
        }
    }
}

/// Where this computer keeps the things Protected Paths guard. Looked up from
/// Windows by [`Places::of_this_computer`]; tests make their own.
#[derive(Debug, Clone, Default)]
pub struct Places {
    pub windows: PathBuf,
    pub program_files: Vec<PathBuf>,
    pub program_data: PathBuf,
    /// The folder holding every profile, e.g. `C:\Users`.
    pub users: PathBuf,
    /// Every profile folder, e.g. `C:\Users\Shen` and `C:\Users\Public`.
    pub profiles: Vec<PathBuf>,
    /// The current user's own folders where Windows says they are now (they may have
    /// been moved), with their names: Documents, OneDrive, AppData\Local, ...
    pub moved: Vec<(PathBuf, String)>,
    pub drives: Vec<char>,
    /// ShiftTree's own folders, with what to call them.
    pub own: Vec<(PathBuf, String)>,
    /// Names that mean this computer in `\\host\C$` paths.
    pub local_hosts: Vec<String>,
}

const COULD_NOT_CHECK: &str = "couldn't check this path";
const INSTALLED: &str = "may break installed programs; uninstall them instead";
const PROFILE_FOLDERS: [&str; 7] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Pictures",
    "Music",
    "Videos",
    "OneDrive",
];

/// A path as lowercase components, the first being `c:` or `\\host\share`.
pub(crate) type Key = Vec<String>;

/// Decides what may be deleted. Build once with the computer's [`Places`].
#[derive(Debug, Clone)]
pub struct Protected {
    /// Forbidden with everything inside.
    whole: Vec<(Key, String)>,
    /// Forbidden themselves; their contents are judged on their own.
    exact: Vec<(Key, String)>,
    /// Everything inside needs caution.
    caution: Vec<(Key, String)>,
    local_hosts: Vec<String>,
}

impl Protected {
    pub fn new(places: &Places) -> Self {
        let hosts: Vec<String> = places
            .local_hosts
            .iter()
            .map(|h| h.to_lowercase())
            .collect();
        let key = |p: &Path| key_of(&p.to_string_lossy(), &hosts);
        let mut whole = Vec::new();
        let mut exact = Vec::new();
        let mut caution = Vec::new();
        let add = |list: &mut Vec<(Key, String)>, p: &Path, reason: String| {
            if let Some(k) = key(p) {
                list.push((k, reason));
            }
        };

        add(&mut whole, &places.windows, "the Windows folder".into());
        for d in &places.drives {
            let root = PathBuf::from(format!("{d}:\\"));
            for (name, what) in [
                (
                    "System Volume Information",
                    "System Volume Information, where Windows keeps restore points",
                ),
                ("$Recycle.Bin", "the Recycle Bin"),
                ("Recovery", "the Windows recovery tools"),
                ("pagefile.sys", "the Windows page file"),
                ("hiberfil.sys", "the hibernation file"),
                ("swapfile.sys", "the Windows swap file"),
            ] {
                add(&mut whole, &root.join(name), what.into());
            }
        }
        for pf in &places.program_files {
            add(
                &mut whole,
                &pf.join("WindowsApps"),
                "installed Store apps".into(),
            );
        }
        for (p, what) in &places.own {
            add(&mut whole, p, what.clone());
        }

        for (p, what) in &places.moved {
            add(&mut exact, p, format!("your {what} folder"));
            if what.starts_with("AppData") {
                add(&mut caution, p, INSTALLED.into());
            }
        }
        for d in &places.drives {
            add(
                &mut exact,
                &PathBuf::from(format!("{d}:\\")),
                format!("the drive {d}:"),
            );
        }
        add(&mut exact, &places.users, "the Users folder".into());
        for profile in &places.profiles {
            let name = profile
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            add(
                &mut exact,
                profile,
                format!("the profile folder for {name}"),
            );
            for f in PROFILE_FOLDERS {
                add(&mut exact, &profile.join(f), format!("{name}'s {f} folder"));
            }
            let app_data = profile.join("AppData");
            add(&mut exact, &app_data, format!("{name}'s AppData folder"));
            add(
                &mut exact,
                &app_data.join("Local"),
                format!("{name}'s AppData\\Local folder"),
            );
            add(
                &mut exact,
                &app_data.join("Roaming"),
                format!("{name}'s AppData\\Roaming folder"),
            );
            add(&mut caution, &app_data, INSTALLED.into());
        }
        for p in places.program_files.iter().chain([&places.program_data]) {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            add(&mut exact, p, format!("the {name} folder"));
            add(&mut caution, p, INSTALLED.into());
        }
        Protected {
            whole,
            exact,
            caution,
            local_hosts: hosts,
        }
    }

    /// Judges a path by its name alone, without looking at the disk.
    pub fn verdict(&self, path: &Path) -> Verdict {
        match key_of(&path.to_string_lossy(), &self.local_hosts) {
            Some(k) => self.verdict_of(&k),
            None => Verdict::Caution(COULD_NOT_CHECK.into()),
        }
    }

    pub(crate) fn verdict_of(&self, n: &Key) -> Verdict {
        if let Some((_, why)) = self.whole.iter().find(|(k, _)| n.starts_with(k)) {
            return Verdict::Forbidden(why.clone());
        }
        if let Some((_, why)) = self.exact.iter().find(|(k, _)| k == n) {
            return Verdict::Forbidden(why.clone());
        }
        let inside = self
            .whole
            .iter()
            .chain(&self.exact)
            .filter(|(k, _)| k.len() > n.len() && k.starts_with(n))
            .min_by_key(|(k, _)| k.len());
        if let Some((_, why)) = inside {
            return Verdict::Forbidden(format!("contains {why}"));
        }
        let near = |(k, _): &&(Key, String)| {
            (n.len() > k.len() && n.starts_with(k)) || (k.len() > n.len() && k.starts_with(n))
        };
        if let Some((_, why)) = self.caution.iter().find(near) {
            return Verdict::Caution(why.clone());
        }
        Verdict::Allowed
    }

    /// Judges a path as it is on disk: also where it really leads, after short 8.3
    /// names are expanded and junctions and symbolic links are followed. The stricter
    /// verdict wins. A junction or link itself is judged where it is, not where it
    /// points, because deleting it removes only the link.
    pub fn check(&self, path: &Path) -> Verdict {
        let mut v = self.verdict(path);
        let is_link = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
        let real = match (is_link, path.parent(), path.file_name()) {
            (true, Some(parent), Some(name)) => {
                real_location(parent).map(|(p, ok)| (p.join(name), ok))
            }
            _ => real_location(path),
        };
        match real {
            Some((p, true)) => v = v.stricter(self.verdict(&p)),
            Some((p, false)) => {
                v = v
                    .stricter(self.verdict(&p))
                    .stricter(Verdict::Caution(COULD_NOT_CHECK.into()));
            }
            None => v = v.stricter(Verdict::Caution(COULD_NOT_CHECK.into())),
        }
        v
    }
}

/// Where a path really is: its longest part that exists, resolved by the filesystem
/// (long names, links followed), plus the rest. `false` when the rest has a short
/// 8.3-looking name that could not be expanded.
fn real_location(path: &Path) -> Option<(PathBuf, bool)> {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(at) {
            let mut out = real;
            let mut ok = true;
            for part in rest.iter().rev() {
                ok &= !Path::new(part).to_string_lossy().contains('~');
                out.push(part);
            }
            return Some((out, ok));
        }
        rest.push(at.file_name()?.to_owned());
        at = at.parent()?;
    }
}

/// The lowercase components of an absolute path, however it is spelled, or None when
/// it cannot be tied to a drive or network share.
pub(crate) fn key_of(path: &str, local_hosts: &[String]) -> Option<Key> {
    let s = path.replace('/', "\\");
    let s = s
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| s.strip_prefix(r"\\.\UNC\"))
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| {
            s.strip_prefix(r"\\?\")
                .or_else(|| s.strip_prefix(r"\\.\"))
                .map(str::to_owned)
        })
        .unwrap_or(s);

    let (root, rest) = if let Some(unc) = s.strip_prefix(r"\\") {
        let mut parts = unc.splitn(3, '\\');
        let host = parts.next().filter(|h| !h.is_empty())?.to_lowercase();
        let share = parts.next().filter(|h| !h.is_empty())?.to_lowercase();
        let rest = parts.next().unwrap_or("");
        let admin = share
            .strip_suffix('$')
            .filter(|l| l.len() == 1 && l.chars().all(|c| c.is_ascii_alphabetic()));
        match admin {
            Some(letter) if local_hosts.contains(&host) || host == "." => {
                (format!("{letter}:"), rest.to_owned())
            }
            // Another computer's whole drive: its own protections are unknown here.
            Some(_) => return None,
            None => (format!(r"\\{host}\{share}"), rest.to_owned()),
        }
    } else {
        let b = s.as_bytes();
        if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
            return None;
        }
        (s[..2].to_lowercase(), s[3..].to_owned())
    };

    let mut key = vec![root];
    for part in rest.split('\\') {
        // `name:stream` names a stream of `name`; `name::$INDEX_ALLOCATION` the folder.
        let part = part.split(':').next().unwrap_or("");
        match part {
            "" | "." => {}
            ".." => {
                if key.len() > 1 {
                    key.pop();
                }
            }
            _ => {
                // Windows ignores trailing dots and spaces in names.
                let trimmed = part.trim_end_matches(['.', ' ']);
                if !trimmed.is_empty() {
                    key.push(trimmed.to_lowercase());
                }
            }
        }
    }
    Some(key)
}

impl Places {
    /// Looks up this computer's places from Windows. ShiftTree's install folder is
    /// added; pass its other folders (e.g. where Snapshots are kept) in `own`.
    #[cfg(windows)]
    pub fn of_this_computer(mut own: Vec<(PathBuf, String)>) -> Places {
        use windows_sys::Win32::UI::Shell::*;
        let known = |id| known_folder(&id);
        let users = known(FOLDERID_UserProfiles).unwrap_or_default();
        let profiles = std::fs::read_dir(&users)
            .map(|dir| {
                dir.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        let mut program_files: Vec<PathBuf> = [FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86]
            .into_iter()
            .filter_map(known)
            .collect();
        program_files.dedup();
        let moved = [
            (FOLDERID_Desktop, "Desktop"),
            (FOLDERID_Documents, "Documents"),
            (FOLDERID_Downloads, "Downloads"),
            (FOLDERID_Pictures, "Pictures"),
            (FOLDERID_Music, "Music"),
            (FOLDERID_Videos, "Videos"),
            (FOLDERID_SkyDrive, "OneDrive"),
            (FOLDERID_Profile, "profile"),
            (FOLDERID_LocalAppData, "AppData\\Local"),
            (FOLDERID_RoamingAppData, "AppData\\Roaming"),
        ]
        .into_iter()
        .filter_map(|(id, name)| Some((known(id)?, name.to_owned())))
        .collect();
        // SAFETY: no arguments; returns a bit mask of drive letters.
        let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
        let drives = (0..26u8)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| (b'A' + i) as char)
            .collect();
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
        {
            own.push((dir, "ShiftTree's install folder".into()));
        }
        let mut local_hosts: Vec<String> = ["localhost", "127.0.0.1", "::1", "[::1]"]
            .map(String::from)
            .to_vec();
        local_hosts.extend(std::env::var("COMPUTERNAME").ok());
        Places {
            windows: known(FOLDERID_Windows).unwrap_or_else(|| PathBuf::from(r"C:\Windows")),
            program_files,
            program_data: known(FOLDERID_ProgramData).unwrap_or_default(),
            users,
            profiles,
            moved,
            drives,
            own,
            local_hosts,
        }
    }
}

/// A known folder's current location, e.g. Documents wherever it was moved to.
#[cfg(windows)]
fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut out: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: `id` is a valid GUID; on success Windows allocates `out`, which is read
    // up to its terminating NUL and then freed with CoTaskMemFree as documented. On
    // failure `out` may still be set and must be freed too.
    unsafe {
        let hr = windows_sys::Win32::UI::Shell::SHGetKnownFolderPath(
            id,
            0,
            std::ptr::null_mut(),
            &mut out,
        );
        let path = (hr >= 0 && !out.is_null()).then(|| {
            let len = (0..).take_while(|&i| *out.add(i) != 0).count();
            PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(
                out, len,
            )))
        });
        windows_sys::Win32::System::Com::CoTaskMemFree(out as *const _);
        path.filter(|p| !p.as_os_str().is_empty())
    }
}
