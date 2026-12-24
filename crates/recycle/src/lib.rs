//! Safe delete (docs/adr/0009): every item is checked again just before it goes, then
//! moved to the Recycle Bin with Windows' own file operation, one at a time. Nothing
//! is ever deleted permanently by ShiftTree.

use std::path::Path;

use rules::{Protected, Verdict};
use shifttree_core::{EntryId, EntryKind, SizeKind, Tree};

/// An item that grew by more than this share of its scanned size *and* by more than
/// [`GREW_BYTES`] has something big and new in it, so it is not deleted unseen.
const GREW_SHARE: u64 = 4; // 25%
const GREW_BYTES: u64 = 100 << 20;

/// Checks an item of the Scan against the disk, just before deleting it. Returns its
/// size on disk now, or why it must be skipped.
pub fn recheck(tree: &Tree, id: EntryId, protected: &Protected) -> Result<u64, String> {
    if holds_cloud_files(tree, id) {
        return Err("it holds files kept online (OneDrive and the like): deleting them frees nothing here and deletes them from the cloud too".into());
    }
    let path = tree.os_path(id);
    let meta = std::fs::symlink_metadata(&path).map_err(|_| "it is no longer there".to_string())?;
    if meta.file_type().is_symlink() {
        return Err("it is now a link (a junction or symbolic link) to somewhere else".into());
    }
    let was_folder = tree.kind(id) == EntryKind::Folder;
    match (was_folder, meta.is_dir()) {
        (true, false) => return Err("it was a folder and is now a file".into()),
        (false, true) => return Err("it was a file and is now a folder".into()),
        _ => {}
    }
    if let Verdict::Forbidden(why) = protected.check(&path) {
        return Err(format!("it is protected: {why}"));
    }
    let now = size_now(&path, meta.is_dir(), meta.len())?;
    let scanned = tree.size(id, SizeKind::OnDisk);
    let grew = now.saturating_sub(scanned);
    if grew > scanned / GREW_SHARE && grew > GREW_BYTES {
        return Err(format!(
            "it grew by {} MB since the scan; scan again to see what is new",
            grew >> 20
        ));
    }
    Ok(now)
}

/// It is, or holds, a Cloud Placeholder.
fn holds_cloud_files(tree: &Tree, id: EntryId) -> bool {
    let mut stack = vec![id];
    while let Some(e) = stack.pop() {
        if tree.is_cloud_placeholder(e) {
            return true;
        }
        stack.extend(tree.children(e));
    }
    false
}

/// Size on disk now: a folder is scanned again, a file rounded up to whole clusters.
fn size_now(path: &Path, is_dir: bool, len: u64) -> Result<u64, String> {
    if !is_dir {
        return Ok(len.div_ceil(4096) * 4096);
    }
    let walked = scan_walk::walk(path, &scan_walk::WalkOptions::default())
        .map_err(|e| format!("it could not be measured again: {e}"))?;
    Ok(walked.tree.size(walked.tree.root(), SizeKind::OnDisk))
}

/// What happened to one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// In the Recycle Bin; `size` is its size on disk when it went.
    Moved { size: u64 },
    /// Not touched, and why.
    Skipped(String),
    /// Windows could not move it, and why; it is still where it was.
    Failed(String),
}

/// One drive's space around a delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveSpace {
    /// e.g. `D:\`.
    pub root: String,
    pub free_before: u64,
    pub free_after: u64,
    /// What the drive's Recycle Bin holds afterwards: the space comes back only once it is emptied.
    pub bin_bytes: u64,
    pub bin_items: u64,
}

/// Everything a delete did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// One per item asked for, in the same order.
    pub results: Vec<(EntryId, Outcome)>,
    /// Total size on disk of the items moved.
    pub moved: u64,
    pub drives: Vec<DriveSpace>,
    pub cancelled: bool,
}

/// Whether a drive's Recycle Bin can take an item, so that nothing is ever deleted for
/// good instead. (A trait so tests can stand in a drive without one.)
pub trait Bins {
    /// `real` is the item's real path (no `subst` letters or junctions on the way).
    fn can_take(&self, real: &Path, size: u64) -> Result<(), String>;
}

/// The Recycle Bins Windows has, from its own settings for each drive.
pub struct WindowsBins;

/// Moves items of the Scan to the Recycle Bin, one at a time: each is checked again
/// first ([`recheck`]), deleted through its real path, and only if its drive's Recycle
/// Bin can take it. `progress` hears (done, total) after each item; setting `cancel`
/// stops before the next one.
pub fn move_to_recycle_bin(
    tree: &Tree,
    ids: &[EntryId],
    protected: &Protected,
    bins: &dyn Bins,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Report {
    move_if(
        tree,
        ids,
        protected,
        bins,
        &mut |_| Ok(None),
        cancel,
        progress,
    )
}

/// A last check of an item just before it goes: why not, or a file to hold open until
/// it is gone.
pub type LastCheck<'a> = dyn FnMut(EntryId) -> Result<Option<std::fs::File>, String> + 'a;

/// [`move_to_recycle_bin`], with one more check of each item after all the others.
pub fn move_if(
    tree: &Tree,
    ids: &[EntryId],
    protected: &Protected,
    bins: &dyn Bins,
    last_check: &mut LastCheck<'_>,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Report {
    let mut report = Report::default();
    let mut roots: Vec<String> = Vec::new();
    for &id in ids {
        if let Some(root) = std::fs::canonicalize(tree.os_path(id))
            .ok()
            .and_then(|p| volume_root(&p))
            && !roots.iter().any(|r| r.eq_ignore_ascii_case(&root))
        {
            roots.push(root);
        }
    }
    let before: Vec<u64> = roots.iter().map(|r| free_space(r).unwrap_or(0)).collect();

    for (i, &id) in ids.iter().enumerate() {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            report.cancelled = true;
            for &rest in &ids[i..] {
                report.results.push((
                    rest,
                    Outcome::Skipped("cancelled before it was moved".into()),
                ));
            }
            break;
        }
        let outcome = move_one(tree, id, protected, bins, last_check);
        if let Outcome::Moved { size } = outcome {
            report.moved += size;
        }
        report.results.push((id, outcome));
        progress(i + 1, ids.len());
    }
    // Stopped during the last item's check.
    report.cancelled |= cancel.load(std::sync::atomic::Ordering::Relaxed)
        && matches!(report.results.last(), Some((_, Outcome::Skipped(_))));

    report.drives = roots
        .iter()
        .zip(before)
        .map(|(root, free_before)| {
            let (bin_bytes, bin_items) = recycle_bin_size(root).unwrap_or((0, 0));
            DriveSpace {
                root: root.clone(),
                free_before,
                free_after: free_space(root).unwrap_or(0),
                bin_bytes,
                bin_items,
            }
        })
        .collect();
    report
}

fn move_one(
    tree: &Tree,
    id: EntryId,
    protected: &Protected,
    bins: &dyn Bins,
    last_check: &mut LastCheck<'_>,
) -> Outcome {
    let size = match recheck(tree, id, protected) {
        Ok(size) => size,
        Err(why) => return Outcome::Skipped(why),
    };
    let real = match real_path(&tree.os_path(id)) {
        Ok(p) => p,
        Err(why) => return Outcome::Skipped(why),
    };
    if let Err(why) = bins.can_take(&real, size) {
        return Outcome::Skipped(why);
    }
    let _held = match last_check(id) {
        Ok(held) => held,
        Err(why) => return Outcome::Skipped(why),
    };
    match recycle_one(&real) {
        Ok(()) => Outcome::Moved { size },
        Err(why) => Outcome::Failed(why),
    }
}

/// Windows' Recycle Bin operation takes ordinary paths up to this long.
const MAX_PATH: usize = 259;

/// The item's real path, with `subst` letters and junctions on the way resolved, in the
/// form the Recycle Bin operation takes.
fn real_path(path: &Path) -> Result<std::path::PathBuf, String> {
    let real = std::fs::canonicalize(path).map_err(|_| "it is no longer there".to_string())?;
    let s = real.to_string_lossy();
    let plain = match s.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned(),
    };
    if plain.encode_utf16().count() > MAX_PATH {
        return Err("its path is too long for the Recycle Bin".into());
    }
    Ok(plain.into())
}

#[cfg(windows)]
fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// The root of the volume holding `path`, e.g. `D:\`.
#[cfg(windows)]
fn volume_root(path: &Path) -> Option<String> {
    let p = wide(path.as_os_str());
    let mut out = [0u16; 1024];
    // SAFETY: both buffers are valid; `out`'s length is passed.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetVolumePathNameW(
            p.as_ptr(),
            out.as_mut_ptr(),
            out.len() as u32,
        )
    };
    let root = from_wide(&out);
    (ok != 0 && !root.is_empty()).then(|| {
        root.strip_prefix(r"\\?\")
            .map(str::to_owned)
            .unwrap_or(root)
    })
}

#[cfg(windows)]
fn free_space(root: &str) -> Option<u64> {
    let r = wide(std::ffi::OsStr::new(root));
    let mut free = 0u64;
    // SAFETY: `r` is NUL-terminated; the out-pointers are valid or null.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            r.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

/// What a drive's Recycle Bin holds: (bytes, items).
#[cfg(windows)]
pub fn recycle_bin_size(root: &str) -> Option<(u64, u64)> {
    use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
    let r = wide(std::ffi::OsStr::new(root));
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    // SAFETY: `r` is NUL-terminated and `info` has its size set.
    let hr = unsafe { SHQueryRecycleBinW(r.as_ptr(), &mut info) };
    (hr >= 0).then(|| (info.i64Size.max(0) as u64, info.i64NumItems.max(0) as u64))
}

/// Moves one item to the Recycle Bin with Windows' own operation, without any dialog.
/// Never deletes for good: callers check [`Bins::can_take`] first, and Windows is
/// also asked to warn rather than delete for good.
#[cfg(windows)]
fn recycle_one(real: &Path) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::*;
    let mut from = wide(real.as_os_str());
    from.push(0); // the list of paths ends with an empty one
    let flags =
        FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING;
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: flags as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: `from` is a double-NUL-terminated path list that outlives the call.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return Err(match code {
            5 => "access denied: it may need administrator rights".into(),
            32 | 33 => "it is in use by another program".into(),
            0x78 => "access denied: it may need administrator rights".into(),
            _ => format!("Windows could not move it (code {code:#x})"),
        });
    }
    if op.fAnyOperationsAborted != 0 {
        return Err("it was not moved: cancelled in Windows' dialog".into());
    }
    if std::fs::symlink_metadata(real).is_ok() {
        return Err("Windows could not move all of it; some files may be in use".into());
    }
    Ok(())
}

#[cfg(windows)]
impl Bins for WindowsBins {
    fn can_take(&self, real: &Path, size: u64) -> Result<(), String> {
        use windows_sys::Win32::Storage::FileSystem::{
            GetDriveTypeW, GetVolumeNameForVolumeMountPointW,
        };
        const DRIVE_FIXED: u32 = 3;
        let root = volume_root(real).ok_or("couldn't tell which drive it is on")?;
        let r = wide(std::ffi::OsStr::new(&root));
        // SAFETY: `r` is NUL-terminated.
        if unsafe { GetDriveTypeW(r.as_ptr()) } != DRIVE_FIXED {
            return Err(
                "this drive has no Recycle Bin (it is removable or a network drive)".into(),
            );
        }
        let mut name = [0u16; 64];
        // SAFETY: `r` is NUL-terminated; `name`'s length is passed.
        let ok = unsafe {
            GetVolumeNameForVolumeMountPointW(r.as_ptr(), name.as_mut_ptr(), name.len() as u32)
        };
        let volume = from_wide(&name);
        let guid = volume
            .find('{')
            .and_then(|a| {
                volume[a..]
                    .find('}')
                    .map(|b| volume[a..a + b + 1].to_owned())
            })
            .filter(|_| ok != 0)
            .ok_or(
                "couldn't confirm this drive has a Recycle Bin, so nothing is deleted from it",
            )?;
        let key =
            format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}");
        let max_mb = reg_dword(&key, "MaxCapacity").ok_or(
            "couldn't confirm this drive has a Recycle Bin, so nothing is deleted from it",
        )?;
        if reg_dword(&key, "NukeOnDelete") == Some(1) {
            return Err(
                "this drive's Recycle Bin is turned off (Windows would delete it for good)".into(),
            );
        }
        if size > u64::from(max_mb) << 20 {
            return Err(format!(
                "it is too big for the Recycle Bin, which holds at most {} MB on this drive",
                max_mb
            ));
        }
        Ok(())
    }
}

#[cfg(windows)]
fn reg_dword(key: &str, value: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let k = wide(std::ffi::OsStr::new(key));
    let v = wide(std::ffi::OsStr::new(value));
    let mut data = 0u32;
    let mut len = 4u32;
    // SAFETY: the strings are NUL-terminated; `data` holds the 4 bytes asked for.
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut len,
        )
    };
    (err == 0).then_some(data)
}

#[cfg(not(windows))]
fn volume_root(_: &Path) -> Option<String> {
    None
}
#[cfg(not(windows))]
fn free_space(_: &str) -> Option<u64> {
    None
}
#[cfg(not(windows))]
pub fn recycle_bin_size(_: &str) -> Option<(u64, u64)> {
    None
}
#[cfg(not(windows))]
fn recycle_one(_: &Path) -> Result<(), String> {
    Err("moving to the Recycle Bin needs Windows".into())
}
#[cfg(not(windows))]
impl Bins for WindowsBins {
    fn can_take(&self, _: &Path, _: u64) -> Result<(), String> {
        Err("moving to the Recycle Bin needs Windows".into())
    }
}

/// The drive holding `path` and its free space now, e.g. (`D:\`, bytes).
pub fn drive_free(path: &Path) -> Option<(String, u64)> {
    let real = std::fs::canonicalize(path).ok()?;
    let root = volume_root(&real)?;
    let free = free_space(&root)?;
    Some((root, free))
}
