//! Batched folder listing on Windows.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_CALL_NOT_IMPLEMENTED, ERROR_INVALID_FUNCTION, ERROR_INVALID_LEVEL,
    ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, ERROR_NOT_SUPPORTED, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FULL_DIR_INFO, FILE_ID_BOTH_DIR_INFO,
    FILE_ID_EXTD_DIR_INFO, FILE_INFO_BY_HANDLE_CLASS, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FileFullDirectoryInfo, FileFullDirectoryRestartInfo,
    FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo, FileIdExtdDirectoryInfo,
    FileIdExtdDirectoryRestartInfo, GetCompressedFileSizeW, GetDiskFreeSpaceExW, GetDiskFreeSpaceW,
    GetFileInformationByHandleEx, GetVolumeInformationW, GetVolumePathNameW, OPEN_EXISTING,
};

use crate::{Drive, Listed};

pub(crate) enum ListError {
    /// The file system does not support this listing call; use the portable fallback.
    Unsupported,
    Io(std::io::Error),
}

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const BUFFER: usize = 64 * 1024;

pub(crate) struct Handle(pub HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful CreateFileW and is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// Folders opened with FILE_FLAG_BACKUP_SEMANTICS then skip the permission check.
pub(crate) fn enable_backup_privilege() -> std::io::Result<()> {
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_BACKUP_NAME,
        SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo handle needs no closing; `token` is a valid out-pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let token = Handle(token);
    let mut wanted = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Attributes: SE_PRIVILEGE_ENABLED,
            ..Default::default()
        }],
    };
    // SAFETY: a constant NUL-terminated name and a valid out-pointer.
    if unsafe {
        LookupPrivilegeValueW(
            std::ptr::null(),
            SE_BACKUP_NAME,
            &mut wanted.Privileges[0].Luid,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `wanted` holds the one privilege it says; the old state is not asked for.
    let (ok, err) = unsafe {
        let ok = AdjustTokenPrivileges(
            token.0,
            0,
            &wanted,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        (ok, GetLastError())
    };
    // It also succeeds when the process does not hold the privilege; only the code tells.
    if ok == 0 || err != 0 {
        return Err(std::io::Error::from_raw_os_error(err as i32));
    }
    Ok(())
}

/// One of the ways to ask for a folder's contents, and where its records keep what.
struct Class {
    first: FILE_INFO_BY_HANDLE_CLASS,
    next: FILE_INFO_BY_HANDLE_CLASS,
    name: usize,
    name_len: usize,
    attributes: usize,
    logical: usize,
    on_disk: usize,
    modified: usize,
    /// Means something only for reparse points.
    reparse_tag: usize,
    /// Where the ID is, and whether it has 128 bits rather than 64.
    id: Option<(usize, bool)>,
}

macro_rules! class {
    ($info:ident, $first:ident, $next:ident, $tag:ident, $id:expr) => {
        Class {
            first: $first,
            next: $next,
            name: std::mem::offset_of!($info, FileName),
            name_len: std::mem::offset_of!($info, FileNameLength),
            attributes: std::mem::offset_of!($info, FileAttributes),
            logical: std::mem::offset_of!($info, EndOfFile),
            on_disk: std::mem::offset_of!($info, AllocationSize),
            modified: std::mem::offset_of!($info, LastWriteTime),
            reparse_tag: std::mem::offset_of!($info, $tag),
            id: $id,
        }
    };
}

/// Best first. FAT, exFAT and older servers don't know the first, but the last one is
/// known everywhere. The older two keep a reparse point's tag in place of `EaSize`.
static CLASSES: [Class; 3] = [
    class!(
        FILE_ID_EXTD_DIR_INFO,
        FileIdExtdDirectoryRestartInfo,
        FileIdExtdDirectoryInfo,
        ReparsePointTag,
        Some((std::mem::offset_of!(FILE_ID_EXTD_DIR_INFO, FileId), true))
    ),
    class!(
        FILE_ID_BOTH_DIR_INFO,
        FileIdBothDirectoryRestartInfo,
        FileIdBothDirectoryInfo,
        EaSize,
        Some((std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileId), false))
    ),
    class!(
        FILE_FULL_DIR_INFO,
        FileFullDirectoryRestartInfo,
        FileFullDirectoryInfo,
        EaSize,
        None
    ),
];

pub(crate) fn list(dir: &Path) -> Result<Vec<Listed>, ListError> {
    list_with(dir, &CLASSES)
}

/// `classes`: the first one that the file system knows is used.
fn list_with(dir: &Path, classes: &[Class]) -> Result<Vec<Listed>, ListError> {
    let mut wide = verbatim(dir).map_err(ListError::Io)?;
    wide.push(0);
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(ListError::Io(std::io::Error::last_os_error()));
    }
    let h = Handle(h);

    // u64 elements keep the buffer 8-byte aligned, as the records require.
    let mut buf = vec![0u64; BUFFER / 8];
    let mut out = Vec::new();
    let mut classes = classes.iter();
    let mut class = classes.next().ok_or(ListError::Unsupported)?;
    let mut ask = class.first;
    loop {
        // SAFETY: the buffer is valid for BUFFER bytes for the duration of the call.
        let ok = unsafe {
            GetFileInformationByHandleEx(h.0, ask, buf.as_mut_ptr().cast(), BUFFER as u32)
        };
        if ok == 0 {
            // SAFETY: no other call intervenes since GetFileInformationByHandleEx.
            let err = unsafe { GetLastError() };
            match err {
                ERROR_NO_MORE_FILES => {
                    fix_externally_stored_sizes(&wide, &mut out);
                    return Ok(out);
                }
                ERROR_INVALID_PARAMETER
                | ERROR_NOT_SUPPORTED
                | ERROR_INVALID_LEVEL
                | ERROR_INVALID_FUNCTION
                | ERROR_CALL_NOT_IMPLEMENTED
                    if ask == class.first =>
                {
                    class = classes.next().ok_or(ListError::Unsupported)?;
                    ask = class.first;
                    continue;
                }
                _ => return Err(ListError::Io(std::io::Error::from_raw_os_error(err as i32))),
            }
        }
        ask = class.next;
        parse(as_bytes(&buf), class, &mut out).map_err(ListError::Io)?;
    }
}

/// The `\\?\` form of `dir`, which Windows accepts beyond the 260-character
/// MAX_PATH limit. The path is made absolute and normalised first, because the
/// verbatim form disables all of Windows' own path parsing (`/`, `.`, `..`).
pub(crate) fn verbatim(dir: &Path) -> std::io::Result<Vec<u16>> {
    const BS: u16 = b'\\' as u16;
    let wide = |p: &Path| p.as_os_str().encode_wide().collect::<Vec<u16>>();
    let is = |w: &[u16], prefix: &str| w.starts_with(&prefix.encode_utf16().collect::<Vec<_>>());
    let raw = wide(dir);
    if is(&raw, r"\\?\") {
        return Ok(raw);
    }
    let abs = wide(&std::path::absolute(dir)?);
    let mut out: Vec<u16> = Vec::with_capacity(abs.len() + 8);
    if is(&abs, r"\\.\") || is(&abs, r"\\?\") {
        out.extend_from_slice(&abs); // device paths are passed through unchanged
    } else if abs.len() > 2 && abs[0] == BS && abs[1] == BS {
        out.extend(r"\\?\UNC\".encode_utf16());
        out.extend_from_slice(&abs[2..]);
    } else {
        out.extend(r"\\?\".encode_utf16());
        out.extend_from_slice(&abs);
    }
    Ok(out)
}

/// Whether the Volume holding `path` is a network share or a spinning disk.
pub(crate) fn drive(path: &Path) -> Drive {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    const DRIVE_REMOTE: u32 = 4;
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    const STORAGE_DEVICE_SEEK_PENALTY_PROPERTY: u32 = 7;

    #[repr(C)]
    struct Query {
        property_id: u32,
        query_type: u32, // PropertyStandardQuery
        additional: [u8; 4],
    }
    #[repr(C)]
    #[derive(Default)]
    struct SeekPenalty {
        version: u32,
        size: u32,
        incurs_seek_penalty: u8,
    }

    let unknown = Drive {
        seek_penalty: None,
        remote: false,
    };
    let Some(volume) = volume_path(path) else {
        return unknown;
    };
    let mut root: Vec<u16> = volume.clone();
    root.push(0);
    // SAFETY: `root` is NUL-terminated and outlives the call.
    if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE {
        return Drive {
            seek_penalty: None,
            remote: true,
        };
    }
    // `D:\` -> `\\.\D:`; `\\?\Volume{...}\` -> `\\?\Volume{...}` (no trailing backslash).
    let mut device: Vec<u16> = if volume.len() == 3 && volume[1] == b':' as u16 {
        r"\\.\"
            .encode_utf16()
            .chain(volume[..2].iter().copied())
            .collect()
    } else {
        volume
            .strip_suffix(&[b'\\' as u16])
            .unwrap_or(&volume)
            .to_vec()
    };
    device.push(0);
    // SAFETY: `device` is NUL-terminated; access 0 only queries device properties (no admin needed).
    let h = unsafe {
        CreateFileW(
            device.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return unknown;
    }
    let h = Handle(h);
    let query = Query {
        property_id: STORAGE_DEVICE_SEEK_PENALTY_PROPERTY,
        query_type: 0,
        additional: [0; 4],
    };
    let mut out = SeekPenalty::default();
    let mut returned = 0u32;
    // SAFETY: in/out buffers are valid, correctly sized locals; no OVERLAPPED.
    let ok = unsafe {
        DeviceIoControl(
            h.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            std::mem::size_of::<Query>() as u32,
            (&raw mut out).cast(),
            std::mem::size_of::<SeekPenalty>() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    let valid = ok != 0 && returned as usize >= std::mem::size_of::<SeekPenalty>() - 3;
    Drive {
        seek_penalty: valid.then_some(out.incurs_seek_penalty != 0),
        remote: false,
    }
}

/// Bytes per cluster of the Volume holding `path`.
pub(crate) fn cluster_size(path: &Path) -> Option<u64> {
    let mut root = volume_path(path)?;
    root.push(0);
    let (mut sectors, mut bytes, mut free, mut total) = (0u32, 0u32, 0u32, 0u32);
    // SAFETY: `root` is NUL-terminated; the out-pointers are valid locals.
    let ok = unsafe {
        GetDiskFreeSpaceW(
            root.as_ptr(),
            &mut sectors,
            &mut bytes,
            &mut free,
            &mut total,
        )
    };
    let size = u64::from(sectors) * u64::from(bytes);
    (ok != 0 && size > 0).then_some(size)
}

/// (total, free) bytes of the Volume holding `path`; free counts all free space,
/// not only what the current user's quota allows.
pub(crate) fn volume_space(path: &Path) -> Option<(u64, u64)> {
    let mut root = volume_path(path)?;
    root.push(0);
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: `root` is NUL-terminated; the out-pointers are valid locals.
    let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) };
    (ok != 0 && total > 0).then_some((total, free))
}

/// The root of the Volume holding `path`, e.g. `D:\`, without the trailing NUL.
pub(crate) fn volume_path(path: &Path) -> Option<Vec<u16>> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut volume = [0u16; 1024];
    // SAFETY: both buffers are valid for the lengths passed and outlive the call.
    if unsafe { GetVolumePathNameW(wide.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) } == 0 {
        return None;
    }
    let len = volume.iter().position(|&c| c == 0)?;
    Some(volume[..len].to_vec())
}

/// The file system name ("NTFS", "ReFS", "exFAT", ...) of the Volume holding `path`.
pub(crate) fn file_system_name(path: &Path) -> Option<String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut volume = [0u16; 1024];
    // SAFETY: both buffers are valid for the lengths passed and outlive the calls.
    if unsafe { GetVolumePathNameW(wide.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) } == 0 {
        return None;
    }
    let mut fs = [0u16; 64];
    // SAFETY: as above; unused out-parameters are null.
    let ok = unsafe {
        GetVolumeInformationW(
            volume.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs.as_mut_ptr(),
            fs.len() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = fs.iter().position(|&c| c == 0).unwrap_or(fs.len());
    Some(String::from_utf16_lossy(&fs[..len]))
}

const CLOUD_ATTRIBUTES: u32 = 0x40_0000 | 0x4_0000 | 0x1000;

/// Files whose data is stored outside the normal stream (WOF / CompactOS
/// compression, used for much of `C:\Windows`) list with 0 clusters even though
/// they are large. For those files only, ask for the real compressed size.
/// Cloud Placeholders are skipped: they really are 0 on disk, and must not be touched.
fn fix_externally_stored_sizes(dir_nul: &[u16], items: &mut [Listed]) {
    let dir = &dir_nul[..dir_nul.len().saturating_sub(1)];
    for item in items.iter_mut() {
        if item.is_dir
            || item.on_disk != 0
            || item.logical <= crate::MAX_RESIDENT
            || item.attributes & CLOUD_ATTRIBUTES != 0
        {
            continue;
        }
        let mut path: Vec<u16> = Vec::with_capacity(dir.len() + item.name.len() + 2);
        path.extend_from_slice(dir);
        path.push(b'\\' as u16);
        path.extend(item.name.encode_wide());
        path.push(0);
        // Keep the listed size if the file has gone.
        if let Some(size) = compressed_size_wide(&path) {
            item.on_disk = size;
        }
    }
}

/// The space a file really uses (`GetCompressedFileSizeW`): for compressed, sparse
/// and WOF files, the allocated clusters. `path` must be NUL-terminated.
fn compressed_size_wide(path: &[u16]) -> Option<u64> {
    use windows_sys::Win32::Foundation::{NO_ERROR, SetLastError};
    let mut high = 0u32;
    // SAFETY: `path` is NUL-terminated and outlives the calls; `high` is a valid out-pointer.
    let low = unsafe {
        SetLastError(NO_ERROR);
        GetCompressedFileSizeW(path.as_ptr(), &mut high)
    };
    const INVALID_FILE_SIZE: u32 = u32::MAX;
    // SAFETY: called right after GetCompressedFileSizeW, as its contract requires.
    if low == INVALID_FILE_SIZE && unsafe { GetLastError() } != NO_ERROR {
        return None;
    }
    Some((u64::from(high) << 32) | u64::from(low))
}

/// [`compressed_size_wide`] for any path, long ones included.
pub(crate) fn compressed_size(path: &Path) -> Option<u64> {
    let mut wide = verbatim(path).ok()?;
    wide.push(0);
    compressed_size_wide(&wide)
}

pub(crate) fn as_bytes(buf: &[u64]) -> &[u8] {
    // SAFETY: u8 has no alignment or validity requirements; the length is in bytes.
    unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), std::mem::size_of_val(buf)) }
}

/// Reads the chain of records, checking every offset and length.
fn parse(bytes: &[u8], class: &Class, out: &mut Vec<Listed>) -> std::io::Result<()> {
    let header = class.name;
    let bad = || {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "malformed directory listing",
        )
    };
    let mut at = 0usize;
    loop {
        let rec = bytes.get(at..).ok_or_else(bad)?;
        if rec.len() < header {
            return Err(bad());
        }
        let u32_at = |o: usize| u32::from_le_bytes([rec[o], rec[o + 1], rec[o + 2], rec[o + 3]]);
        let u64_at = |o: usize| {
            let mut a = [0u8; 8];
            a.copy_from_slice(&rec[o..o + 8]);
            u64::from_le_bytes(a)
        };
        let next = u32_at(0) as usize;
        let name_len = u32_at(class.name_len) as usize;
        let name_bytes = rec.get(header..header + name_len).ok_or_else(bad)?;
        let name: Vec<u16> = name_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let dots = name == [b'.' as u16] || name == [b'.' as u16, b'.' as u16];
        let name = <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&name);

        if !dots {
            let attributes = u32_at(class.attributes);
            let file_id = class.id.map_or((0, 0), |(at, long)| {
                (u64_at(at), if long { u64_at(at + 8) } else { 0 })
            });
            out.push(Listed {
                name,
                is_dir: attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
                logical: u64_at(class.logical),
                on_disk: u64_at(class.on_disk),
                attributes,
                reparse_tag: if attributes & crate::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    u32_at(class.reparse_tag)
                } else {
                    0
                },
                file_id: (file_id != (0, 0)).then_some(file_id),
                modified: crate::unix_seconds(u64_at(class.modified)).unwrap_or(0),
                settled: false,
            });
        }
        if next == 0 {
            return Ok(());
        }
        at = at.checked_add(next).ok_or_else(bad)?;
    }
}

#[cfg(test)]
mod tests {
    use super::{CLASSES, list_with, verbatim};
    use std::path::Path;

    #[test]
    fn every_way_to_list_a_folder_says_the_same() -> Result<(), Box<dyn std::error::Error>> {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
        std::fs::create_dir_all(&target)?;
        // Not `\\?\` nor `/`, which mklink doesn't take.
        let target = target.canonicalize()?.display().to_string();
        let dir = tempfile::tempdir_in(target.trim_start_matches(r"\\?\"))?;
        let root = dir.path();
        std::fs::create_dir(root.join("folder"))?;
        std::fs::write(root.join("tiny"), "x")?;
        // Enough for several buffers.
        for i in 0..900 {
            std::fs::write(
                root.join(format!("{i} {}.bin", "long name ".repeat(9))),
                vec![1; i * 9],
            )?;
        }
        let link = root.join("link").display().to_string();
        let to = root.join("folder").display().to_string();
        std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J", &link, &to])
            .output()?;
        let of = |n: usize, id: bool| -> Result<Vec<_>, Box<dyn std::error::Error>> {
            let items = list_with(root, &CLASSES[n..=n]).map_err(|_| format!("class {n}"))?;
            let mut v: Vec<_> = items
                .into_iter()
                .map(|i| {
                    let same = (i.is_dir, i.logical, i.on_disk, i.attributes, i.reparse_tag);
                    (i.name, same, i.modified, i.file_id.filter(|_| id))
                })
                .collect();
            v.sort();
            Ok(v)
        };
        let best = of(0, true)?;
        assert_eq!(best.len(), 903);
        assert!(best.iter().any(|i| i.1.4 == 0xA000_0003), "no junction");
        assert_eq!(of(1, true)?, best);
        assert_eq!(of(2, false)?, of(0, false)?);
        assert!(list_with(root, &[]).is_err());
        Ok(())
    }

    fn v(p: &str) -> String {
        verbatim(Path::new(p))
            .map(|w| String::from_utf16_lossy(&w))
            .unwrap_or_else(|e| format!("error: {e}"))
    }

    #[test]
    fn drive_paths_get_the_verbatim_prefix_and_are_normalised() {
        assert_eq!(v(r"D:\Games\a"), r"\\?\D:\Games\a");
        assert_eq!(v("D:/Games/./b/../a"), r"\\?\D:\Games\a");
    }

    #[test]
    fn network_shares_use_the_unc_form() {
        assert_eq!(v(r"\\nas\media\films"), r"\\?\UNC\nas\media\films");
    }

    #[test]
    fn paths_already_verbatim_or_device_paths_are_left_alone() {
        assert_eq!(v(r"\\?\D:\x"), r"\\?\D:\x");
        assert_eq!(v(r"\\.\C:"), r"\\.\C:");
    }

    #[test]
    fn relative_paths_become_absolute() {
        let r = v("some-folder");
        assert!(
            r.starts_with(r"\\?\") && r.ends_with(r"\some-folder"),
            "{r}"
        );
    }
}
