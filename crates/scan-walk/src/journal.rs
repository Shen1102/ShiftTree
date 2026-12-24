//! Reads the NTFS change journal without admin rights, and finds the folders it names.
//!
//! Without admin rights Windows leaves the names out of the records, which is fine:
//! the file IDs are enough to open each folder and ask where it is now.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{Error, ErrorKind, Result};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ExtendedFileIdType, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_ID_128, FILE_ID_DESCRIPTOR, FILE_ID_DESCRIPTOR_0, FILE_ID_INFO, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileIdInfo, FileStandardInfo, FindClose,
    FindFirstFileNameW, FindNextFileNameW, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
    OPEN_EXISTING, OpenFileById,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use crate::win::{Handle, verbatim, volume_path};

/// A file's 128-bit ID as (low, high) halves.
pub(crate) type FileId = (u64, u64);

const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00F4;
const FSCTL_READ_UNPRIVILEGED_USN_JOURNAL: u32 = 0x0009_03AB;
const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

const REASON_FILE_CREATE: u32 = 0x0000_0100;
const REASON_SECURITY_CHANGE: u32 = 0x0000_0800;
const REASON_RENAME_NEW_NAME: u32 = 0x0000_2000;
const REASON_HARD_LINK_CHANGE: u32 = 0x0001_0000;
const REASON_REPARSE_POINT_CHANGE: u32 = 0x0010_0000;
const REASON_CLOSE: u32 = 0x8000_0000;

/// A point in a Volume's change journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mark {
    pub journal: u64,
    pub next: i64,
}

/// Files that something has changed and not closed yet, with the folder each is in.
pub(crate) type Open = HashMap<FileId, FileId>;

/// What changed on a whole Volume.
#[derive(Debug, Default)]
pub(crate) struct Changes {
    /// Folders in which something changed, so they must be listed again.
    pub parents: HashSet<FileId>,
    /// Folders that are new, were moved, or may now be readable (or no longer be):
    /// nothing known about what is inside them counts.
    pub fresh: HashSet<FileId>,
    /// Files that gained or lost a name.
    pub relinked: HashSet<FileId>,
    /// Every file that changed in any way.
    pub files: HashSet<FileId>,
}

/// An opened Volume, for its journal and for opening files by ID.
pub(crate) struct Volume(Handle);

// SAFETY: Windows handles may be used from any thread, and every call made with this one
// is synchronous and changes nothing.
unsafe impl Sync for Volume {}

fn open(wide: &[u16]) -> Result<Handle> {
    // SAFETY: callers pass NUL-terminated strings, which outlive the call. Access 0
    // only allows asking about the item.
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            SHARE_ALL,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(Error::last_os_error());
    }
    Ok(Handle(h))
}

fn bad() -> Error {
    Error::new(ErrorKind::InvalidData, "malformed change journal")
}

fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    let b = b.get(at..).and_then(<[u8]>::first_chunk);
    b.map(|b| u32::from_le_bytes(*b)).ok_or_else(bad)
}

fn u64_at(b: &[u8], at: usize) -> Result<u64> {
    let b = b.get(at..).and_then(<[u8]>::first_chunk);
    b.map(|b| u64::from_le_bytes(*b)).ok_or_else(bad)
}

impl Volume {
    /// The Volume holding `path`.
    pub fn open(path: &Path) -> Result<Self> {
        let mut root = volume_path(path).ok_or_else(Error::last_os_error)?;
        root.push(0);
        Ok(Self(open(&root)?))
    }

    fn control(&self, code: u32, input: &[u8], out: &mut [u64]) -> Result<usize> {
        let mut got = 0u32;
        // SAFETY: both buffers are valid for the sizes given; no OVERLAPPED.
        let ok = unsafe {
            DeviceIoControl(
                self.0.0,
                code,
                input.as_ptr().cast(),
                input.len() as u32,
                out.as_mut_ptr().cast(),
                std::mem::size_of_val(out) as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(Error::last_os_error());
        }
        Ok(got as usize)
    }

    /// Where the journal is now, and the oldest position it still holds.
    pub fn mark(&self) -> Result<(Mark, i64)> {
        let mut out = [0u64; 10];
        if self.control(FSCTL_QUERY_USN_JOURNAL, &[], &mut out)? < 24 {
            return Err(bad());
        }
        let mark = Mark {
            journal: out[0],
            next: out[2] as i64,
        };
        Ok((mark, out[1] as i64))
    }

    /// Everything that changed from `since` up to `until`. NTFS notes each kind of change
    /// to a file only once until everyone has closed it, so the files in `open` (those open
    /// at `since`) count as changed: more may have been written to them without a word.
    /// `open` is then brought up to `until`. Windows reports an error if the journal no
    /// longer reaches back to `since`, or was made anew.
    pub fn changes(&self, since: Mark, until: Mark, open: &mut Open) -> Result<Changes> {
        let mut all = Changes::default();
        all.parents.extend(open.values());
        all.files.extend(open.keys());
        self.read(since, until, |records| {
            each(records, |r| {
                // Later ones are for the next time, in both.
                if (u64_at(r, 40)? as i64) < until.next {
                    note(r, &mut all)?;
                    still_open(r, open)?;
                }
                Ok(())
            })
        })?;
        Ok(all)
    }

    /// The files that were open for changes at `at`, as far back as the journal tells.
    pub fn open_at(&self, oldest: i64, at: Mark) -> Result<Open> {
        let mut open = Open::new();
        self.changes(Mark { next: oldest, ..at }, at, &mut open)?;
        Ok(open)
    }

    /// The position of the first change made at or after `time` (a FILETIME), or `now`.
    pub fn mark_at(&self, time: u64, oldest: i64, now: Mark) -> Result<Mark> {
        let mut first = None;
        self.read(
            Mark {
                next: oldest,
                ..now
            },
            now,
            |records| {
                each(records, |r| {
                    if first.is_none() && u64_at(r, 48)? >= time {
                        first = Some(u64_at(r, 40)? as i64);
                    }
                    Ok(())
                })
            },
        )?;
        Ok(Mark {
            next: first.unwrap_or(now.next),
            ..now
        })
    }

    fn read(
        &self,
        since: Mark,
        until: Mark,
        mut take: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let mut at = since.next;
        let mut buf = vec![0u64; (1 << 20) / 8];
        while at < until.next {
            // READ_USN_JOURNAL_DATA_V1: from here, every reason, don't wait, records
            // with 128-bit IDs (version 3).
            let mut ask = Vec::with_capacity(48);
            ask.extend_from_slice(&at.to_le_bytes());
            ask.extend_from_slice(&u32::MAX.to_le_bytes());
            ask.extend_from_slice(&[0; 4 + 8 + 8]);
            ask.extend_from_slice(&since.journal.to_le_bytes());
            ask.extend_from_slice(&3u16.to_le_bytes());
            ask.extend_from_slice(&3u16.to_le_bytes());
            ask.extend_from_slice(&[0; 4]);
            let got = self.control(FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, &ask, &mut buf)?;
            let bytes = crate::win::as_bytes(&buf).get(..got).ok_or_else(bad)?;
            let next = u64_at(bytes, 0)? as i64;
            take(&bytes[8..])?;
            if next <= at {
                break;
            }
            at = next;
        }
        Ok(())
    }

    /// Where the item with this ID is now; None if it is gone or may not be opened.
    pub fn path_of(&self, id: FileId) -> Result<Option<PathBuf>> {
        let opened = self.open_id(id, 0);
        match opened.and_then(|h| final_path(&h)) {
            Ok(p) => Ok(Some(p)),
            Err(e) => gone_or(e).map(|()| None),
        }
    }

    /// (Logical Size, allocated bytes, number of names) of the file with this ID, as the
    /// file itself has it; None if it can't be asked.
    pub fn measure(&self, id: FileId) -> Option<(u64, u64, u32)> {
        // The link itself, never what it points to (nor a download from the cloud).
        let h = self.open_id(id, FILE_FLAG_OPEN_REPARSE_POINT).ok()?;
        let mut info = FILE_STANDARD_INFO::default();
        // SAFETY: a valid handle and an out-buffer of the size given.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                h.0,
                FileStandardInfo,
                (&raw mut info).cast(),
                std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
            )
        };
        (ok != 0).then_some((
            info.EndOfFile as u64,
            info.AllocationSize as u64,
            info.NumberOfLinks,
        ))
    }

    fn open_id(&self, id: FileId, flags: u32) -> Result<Handle> {
        let mut bytes = [0u8; 16];
        bytes[..8].copy_from_slice(&id.0.to_le_bytes());
        bytes[8..].copy_from_slice(&id.1.to_le_bytes());
        let what = FILE_ID_DESCRIPTOR {
            dwSize: std::mem::size_of::<FILE_ID_DESCRIPTOR>() as u32,
            Type: ExtendedFileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 {
                ExtendedFileId: FILE_ID_128 { Identifier: bytes },
            },
        };
        // SAFETY: a valid Volume handle and a descriptor that outlives the call.
        let h = unsafe {
            OpenFileById(
                self.0.0,
                &what,
                0,
                SHARE_ALL,
                std::ptr::null(),
                FILE_FLAG_BACKUP_SEMANTICS | flags,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(Error::last_os_error());
        }
        Ok(Handle(h))
    }
}

/// Ok for the errors that mean an item was deleted, or is closed to this user (so a
/// Walk Scan could not have seen into it either).
fn gone_or(e: Error) -> Result<()> {
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_PATH_NOT_FOUND: i32 = 3;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_INVALID_PARAMETER: i32 = 87; // what OpenFileById says for a dead ID
    const ERROR_DELETE_PENDING: i32 = 303;
    match e.raw_os_error() {
        Some(
            ERROR_FILE_NOT_FOUND
            | ERROR_PATH_NOT_FOUND
            | ERROR_ACCESS_DENIED
            | ERROR_INVALID_PARAMETER
            | ERROR_DELETE_PENDING,
        ) => Ok(()),
        _ => Err(e),
    }
}

/// Goes through USN_RECORD_V3s, checking every length; each has at least 76 bytes.
fn each(mut bytes: &[u8], mut f: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    while !bytes.is_empty() {
        let len = u32_at(bytes, 0)? as usize;
        let record = bytes.get(..len).filter(|r| r.len() >= 76).ok_or_else(bad)?;
        bytes = &bytes[len..];
        if u32_at(record, 4)? & 0xFFFF != 3 {
            return Err(bad());
        }
        f(record)?;
    }
    Ok(())
}

/// Keeps `open` at the files whose latest record is not about being closed, with their folder.
fn still_open(record: &[u8], open: &mut Open) -> Result<()> {
    let id = (u64_at(record, 8)?, u64_at(record, 16)?);
    let folder = u32_at(record, 68)? & FILE_ATTRIBUTE_DIRECTORY != 0;
    if folder || u32_at(record, 56)? & REASON_CLOSE != 0 {
        open.remove(&id);
    } else {
        open.insert(id, (u64_at(record, 24)?, u64_at(record, 32)?));
    }
    Ok(())
}

/// Sorts one change into what must be read again.
fn note(record: &[u8], all: &mut Changes) -> Result<()> {
    let id = (u64_at(record, 8)?, u64_at(record, 16)?);
    let parent = (u64_at(record, 24)?, u64_at(record, 32)?);
    let reason = u32_at(record, 56)?;
    let attributes = u32_at(record, 68)?;
    all.parents.insert(parent);
    const FRESH: u32 = REASON_FILE_CREATE
        | REASON_RENAME_NEW_NAME
        | REASON_SECURITY_CHANGE
        | REASON_REPARSE_POINT_CHANGE;
    if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        if reason & FRESH != 0 {
            all.fresh.insert(id);
        }
    } else {
        all.files.insert(id);
        if reason & REASON_HARD_LINK_CHANGE != 0 {
            all.relinked.insert(id);
        }
    }
    Ok(())
}

fn final_path(h: &Handle) -> Result<PathBuf> {
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: a valid handle, and a buffer of the length given.
        let n = unsafe { GetFinalPathNameByHandleW(h.0, buf.as_mut_ptr(), buf.len() as u32, 0) };
        match n as usize {
            0 => return Err(Error::last_os_error()),
            n if n < buf.len() => return Ok(OsString::from_wide(&buf[..n]).into()),
            n => buf.resize(n + 1, 0),
        }
    }
}

/// The folder's ID and its real path (`\\?\D:\…`).
pub(crate) fn identify(folder: &Path) -> Result<(FileId, PathBuf)> {
    let mut wide = verbatim(folder)?;
    wide.push(0);
    let h = open(&wide)?;
    let mut info = FILE_ID_INFO::default();
    // SAFETY: a valid handle and an out-buffer of the size given.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            h.0,
            FileIdInfo,
            (&raw mut info).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(Error::last_os_error());
    }
    let id = info.FileId.Identifier;
    Ok(((u64_at(&id, 0)?, u64_at(&id, 8)?), final_path(&h)?))
}

/// Every name of the file at `path` (a `\\?\D:\…` path), as such paths.
pub(crate) fn names_of(path: &Path) -> Result<Vec<PathBuf>> {
    struct Find(HANDLE);
    impl Drop for Find {
        fn drop(&mut self) {
            // SAFETY: from a successful FindFirstFileNameW, closed once.
            unsafe { FindClose(self.0) };
        }
    }
    let volume = path.components().next().ok_or_else(bad)?;
    let mut wide = verbatim(path)?;
    wide.push(0);
    let mut buf = vec![0u16; 1 << 15];
    let mut len = buf.len() as u32;
    // SAFETY: `wide` is NUL-terminated; `buf` holds `len` units.
    let h = unsafe { FindFirstFileNameW(wide.as_ptr(), 0, &mut len, buf.as_mut_ptr()) };
    if h == INVALID_HANDLE_VALUE {
        return gone_or(Error::last_os_error()).map(|()| Vec::new());
    }
    let find = Find(h);
    let mut names = Vec::new();
    loop {
        let end = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
        let mut full = volume.as_os_str().to_owned();
        full.push(OsString::from_wide(&buf[..end]));
        names.push(full.into());
        len = buf.len() as u32;
        // SAFETY: a valid find handle; `buf` holds `len` units.
        if unsafe { FindNextFileNameW(find.0, &mut len, buf.as_mut_ptr()) } == 0 {
            let e = Error::last_os_error();
            return if e.raw_os_error() == Some(ERROR_MORE_DATA as i32) {
                Err(e)
            } else {
                Ok(names) // no more names
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Changes, Open, each, note, still_open};

    fn parse(bytes: &[u8], all: &mut Changes) -> std::io::Result<()> {
        each(bytes, |r| note(r, all))
    }

    fn record(id: u64, parent: u64, reason: u32, attributes: u32) -> Vec<u8> {
        let mut r = vec![0u8; 80];
        r[0] = 80;
        r[4] = 3;
        r[8..16].copy_from_slice(&id.to_le_bytes());
        r[24..32].copy_from_slice(&parent.to_le_bytes());
        r[56..60].copy_from_slice(&reason.to_le_bytes());
        r[68..72].copy_from_slice(&attributes.to_le_bytes());
        r
    }

    #[test]
    fn records_are_sorted_into_what_must_be_read_again() {
        let mut bytes = record(5, 1, 0x2, 0); // a file grew
        bytes.extend(record(6, 2, 0x100, 0x10)); // a new folder
        bytes.extend(record(7, 3, 0x1_0000, 0)); // a new name for a file
        let mut c = Changes::default();
        assert!(parse(&bytes, &mut c).is_ok());
        assert_eq!(c.parents, [(1, 0), (2, 0), (3, 0)].into());
        assert_eq!(c.fresh, [(6, 0)].into());
        assert_eq!(c.relinked, [(7, 0)].into());
        assert_eq!(c.files, [(5, 0), (7, 0)].into());
    }

    #[test]
    fn files_count_as_open_until_a_record_says_closed() {
        let mut open = Open::new();
        for (id, parent, reason, attributes) in [
            (5, 1, 0x2, 0),
            (6, 1, 0x2, 0),
            (6, 1, 0x8000_0002, 0),
            (7, 1, 0x100, 0x10), // a folder
            (5, 2, 0x2002, 0),   // renamed while open
        ] {
            assert!(still_open(&record(id, parent, reason, attributes), &mut open).is_ok());
        }
        assert_eq!(open, [((5, 0), (2, 0))].into());
    }

    #[test]
    fn damaged_records_are_refused() {
        let good = record(5, 1, 0x2, 0);
        for (at, value) in [(0, 0u8), (0, 20), (0, 200), (4, 2)] {
            let mut bad = good.clone();
            bad[at] = value;
            assert!(
                parse(&bad, &mut Changes::default()).is_err(),
                "{at} {value}"
            );
        }
        assert!(parse(&good[..40], &mut Changes::default()).is_err());
    }
}
