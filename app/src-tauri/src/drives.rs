//! The Volumes offered on the start screen.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    /// e.g. `C:\`
    pub path: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
    pub kind: &'static str,
    /// e.g. `NTFS`, `FAT32`; empty when Windows can't say.
    pub file_system: String,
}

/// The file system of the volume whose root is `root` (e.g. `C:\`).
#[cfg(windows)]
pub fn file_system(root: &str) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
    let wide: Vec<u16> = std::ffi::OsStr::new(root)
        .encode_wide()
        .chain([0])
        .collect();
    let mut fs = [0u16; 64];
    // SAFETY: `wide` is NUL-terminated; `fs` is a valid buffer of the given length; other outputs are unused.
    let ok = unsafe {
        GetVolumeInformationW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs.as_mut_ptr(),
            fs.len() as u32,
        )
    };
    let len = fs.iter().position(|&c| c == 0).unwrap_or(0);
    (ok != 0).then(|| String::from_utf16_lossy(&fs[..len]))
}

#[cfg(not(windows))]
pub fn file_system(_root: &str) -> Option<String> {
    None
}

/// Whether `path` is a whole drive (`C:\`), the only thing a Fast Scan reads.
pub fn is_drive_root(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || (b.len() == 3 && (b[2] == b'\\' || b[2] == b'/')))
}

#[cfg(windows)]
pub fn list() -> Vec<Drive> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_REMOTE: u32 = 4;

    // SAFETY: no arguments; returns a bitmask of drive letters.
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u8 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let path = format!("{}:\\", (b'A' + i) as char);
        let wide: Vec<u16> = std::ffi::OsStr::new(&path)
            .encode_wide()
            .chain([0])
            .collect();
        // SAFETY: `wide` is NUL-terminated and outlives each call; out-pointers are valid locals.
        let kind = match unsafe { GetDriveTypeW(wide.as_ptr()) } {
            DRIVE_FIXED => "fixed",
            DRIVE_REMOVABLE => "removable",
            DRIVE_REMOTE => "network",
            _ => continue,
        };
        let (mut free, mut total) = (0u64, 0u64);
        // SAFETY: as above.
        if unsafe {
            GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut())
        } == 0
        {
            continue; // e.g. an empty card reader
        }
        let mut name = [0u16; 261];
        // SAFETY: as above; `name` holds MAX_PATH + 1 UTF-16 units.
        let ok = unsafe {
            GetVolumeInformationW(
                wide.as_ptr(),
                name.as_mut_ptr(),
                name.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        };
        let len = name.iter().position(|&c| c == 0).unwrap_or(0);
        let label = if ok != 0 {
            String::from_utf16_lossy(&name[..len])
        } else {
            String::new()
        };
        let file_system = file_system(&path).unwrap_or_default();
        out.push(Drive {
            path,
            label,
            total,
            free,
            kind,
            file_system,
        });
    }
    out
}

#[cfg(not(windows))]
pub fn list() -> Vec<Drive> {
    vec![Drive {
        path: "/".into(),
        label: String::new(),
        total: 0,
        free: 0,
        kind: "fixed",
        file_system: String::new(),
    }]
}
