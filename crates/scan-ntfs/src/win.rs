//! Fast Scan of a live drive: opens `\\.\X:` (admin only), reads `$MFT`, and fills
//! the gaps `$MFT` alone leaves with the same Windows calls the Walk Scan uses, so
//! both modes measure alike.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use ntfs_ng::source::{Device, DeviceOptions};
use ntfs_ng::volume::Volume;
use scan_walk::sys;

use crate::{Candidate, FastError, FastOptions, FastResult, scan_mft};

/// eDirStat measured 8 threads as faster than more, at a third of the CPU time.
const MAX_THREADS: usize = 8;
/// More threads only make a spinning disk's head jump around.
const HDD_THREADS: usize = 2;

/// Fast Scan of the NTFS drive whose root is `root` (`C:\` or `C:`). Needs admin rights.
pub fn fast_scan(root: &Path, opts: &FastOptions) -> Result<FastResult, FastError> {
    let letter =
        drive_letter(root).ok_or_else(|| FastError::NotADrive(root.display().to_string()))?;
    let volume = format!("{letter}:");
    let device = Device::open(
        format!(r"\\.\{volume}"),
        DeviceOptions {
            unbuffered: true,
            ..Default::default()
        },
    )
    .map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied if !is_elevated() => FastError::NeedsAdmin,
        std::io::ErrorKind::PermissionDenied => FastError::AccessDenied(e.to_string()),
        _ => FastError::Io(format!(r"opening \\.\{volume}: {e}")),
    })?;
    let vol = Volume::open(device).map_err(|e| match e {
        ntfs_ng::Error::Io(e) => FastError::Io(e.to_string()),
        e => FastError::NotNtfs(e.to_string()),
    })?;

    // `$MFT`'s own bitmap of records in use, so free records are not read at all.
    let bitmap = std::fs::read(format!(r"{volume}\$MFT::$BITMAP"))
        .ok()
        .filter(|b| (b.len() as u64).saturating_mul(8) >= vol.mft().records());

    let threads = match opts.threads {
        0 if sys::seek_penalty(root) == Some(true) => HDD_THREADS,
        0 => std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .min(MAX_THREADS),
        n => n,
    };
    let opts = FastOptions {
        threads,
        ..opts.clone()
    };
    scan_mft(vol.mft(), &volume, &opts, bitmap.as_deref(), &mut fill_gap)
}

/// Whether this process runs with admin rights (an elevated token).
pub fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the current-process pseudo handle needs no closing; `token` is a valid out-pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut len = 0u32;
    // SAFETY: `token` is open; the buffer is a TOKEN_ELEVATION of the size given.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    };
    // SAFETY: opened above, closed once.
    unsafe { CloseHandle(token) };
    ok != 0 && elevation.TokenIsElevated != 0
}

/// Asks Windows for what `$MFT` alone does not tell exactly.
fn fill_gap(c: Candidate<'_>) {
    let path = c.path();
    let path = Path::new(&path);
    if c.check_size {
        // WOF (CompactOS) files keep their data in a stream the record does not count,
        // and a record without its data attribute has only a stale size.
        if let Ok(m) = std::fs::symlink_metadata(path) {
            c.entry.logical = m.len();
        }
        if let Some(size) = sys::compressed_size(path) {
            c.entry.on_disk = size;
        }
    }
    if c.check_name
        && let Some(dir) = path.parent()
        && let Ok(names) = sys::list_names(dir)
        && let Some(exact) = names.iter().find(|n| n.to_string_lossy() == c.entry.name)
    {
        c.entry.exact_name = Some(exact.encode_wide().collect());
    }
}

/// `C` for `C:\`, `C:` or `\\?\C:\`; None for anything that is not a whole drive.
fn drive_letter(root: &Path) -> Option<char> {
    let s = root.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let mut chars = s.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (chars.next() == Some(':') && matches!(chars.as_str(), "" | "\\" | "/"))
        .then(|| letter.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::drive_letter;
    use std::path::Path;

    #[test]
    fn only_whole_drives_are_accepted() {
        assert_eq!(drive_letter(Path::new(r"C:\")), Some('C'));
        assert_eq!(drive_letter(Path::new("d:")), Some('D'));
        assert_eq!(drive_letter(Path::new(r"\\?\E:\")), Some('E'));
        assert_eq!(drive_letter(Path::new(r"C:\Windows")), None);
        assert_eq!(drive_letter(Path::new(r"\\nas\share")), None);
        assert_eq!(drive_letter(Path::new("relative")), None);
    }
}
