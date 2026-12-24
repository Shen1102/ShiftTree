//! The messages between the app and the Scanner.
//!
//! Every message is a frame: `len u64 LE · kind u8 · payload (len bytes)`. Strings
//! are `u32 count + UTF-8`; paths are `u32 count + UTF-16 units` so names that are
//! not valid Unicode arrive exactly. The finished Tree travels inside `Done` in
//! Snapshot format, whose reader validates it before the app uses it.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use scan_walk::{PreviewRow, RowKind};

/// Bumped when the messages change; the app refuses a Scanner that says otherwise.
pub const VERSION: u16 = 4;
/// Largest payload for any message except `Done` and those about changes.
const MAX_SMALL: u64 = 1 << 20;
/// Largest message about what changed, in either direction.
const MAX_CHANGES: u64 = 1 << 30;
/// Largest `Done` payload (the Snapshot inside it).
const MAX_DONE: u64 = 16 << 30;
/// Most rows in a `Preview`: 128 folders, the loose files and "Other".
pub const MAX_PREVIEW_ROWS: usize = 130;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Folder-by-folder listing; needs no admin rights.
    Walk,
    /// Reads the `$MFT` directly; needs admin rights and NTFS.
    Fast,
}

/// App → Scanner. The Scanner obeys nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// `threads` 0 means "choose for this drive". `preview_ms` is how often to send
    /// a `Preview` (0: never).
    Scan {
        path: PathBuf,
        mode: Mode,
        threads: u32,
        preview_ms: u32,
    },
    /// What changed in `path` since a Scan (`scan_walk::collect`). `since` is a
    /// `Position` as bytes; more than `most` changed folders are not worth sending.
    Changes {
        path: PathBuf,
        since: Vec<u8>,
        most: u64,
    },
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedItem {
    pub path: PathBuf,
    pub reason: String,
}

/// Scanner → app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// First message after connecting.
    Hello {
        version: u16,
    },
    /// `total` is what `entries` counts up to, when known (Fast Scan); else 0.
    Progress {
        entries: u64,
        elapsed_ms: u64,
        total: u64,
    },
    /// Running totals per top-level folder (Walk Scan).
    Preview {
        rows: Vec<PreviewRow>,
    },
    /// The Scan finished. `snapshot` is the Tree in Snapshot format; `skipped`
    /// is capped, `skipped_total` is the true count.
    Done {
        skipped: Vec<SkippedItem>,
        skipped_total: u64,
        /// MFT records a Fast Scan had to skip (damaged or unreadable).
        damaged_records: u64,
        snapshot: Vec<u8>,
    },
    /// The answer to `Request::Changes`: a `Changed` as bytes.
    Changes {
        changed: Vec<u8>,
    },
    Failed {
        cancelled: bool,
        message: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("the other side closed the connection")]
    Closed,
    #[error("message is too large")]
    TooLarge,
    #[error("malformed message: {0}")]
    Malformed(&'static str),
    #[error(transparent)]
    Io(#[from] io::Error),
}

const SCAN: u8 = 1;
const CANCEL: u8 = 2;
const CHANGES: u8 = 3;
const HELLO: u8 = 1;
const PROGRESS: u8 = 2;
const DONE: u8 = 3;
const FAILED: u8 = 4;
const PREVIEW: u8 = 5;
const CHANGED: u8 = 6;

pub fn write_request(w: &mut impl Write, r: &Request) -> io::Result<()> {
    let mut p = Vec::new();
    let kind = match r {
        Request::Scan {
            path,
            mode,
            threads,
            preview_ms,
        } => {
            put_path(&mut p, path);
            p.push(match mode {
                Mode::Walk => 0,
                Mode::Fast => 1,
            });
            p.extend_from_slice(&threads.to_le_bytes());
            p.extend_from_slice(&preview_ms.to_le_bytes());
            SCAN
        }
        Request::Changes { path, since, most } => {
            put_path(&mut p, path);
            p.extend_from_slice(&most.to_le_bytes());
            p.extend_from_slice(since);
            CHANGES
        }
        Request::Cancel => CANCEL,
    };
    frame(w, kind, &p)
}

pub fn read_request(r: &mut impl Read) -> Result<Request, ProtocolError> {
    let (kind, payload) = read_frame(r, |k| match k {
        SCAN | CANCEL => Some(MAX_SMALL),
        CHANGES => Some(MAX_CHANGES),
        _ => None,
    })?;
    let mut c = Cursor(&payload);
    let req = match kind {
        SCAN => {
            let path = c.path()?;
            let mode = match c.u8()? {
                0 => Mode::Walk,
                1 => Mode::Fast,
                _ => return Err(ProtocolError::Malformed("scan mode")),
            };
            Request::Scan {
                path,
                mode,
                threads: c.u32()?,
                preview_ms: c.u32()?,
            }
        }
        CHANGES => Request::Changes {
            path: c.path()?,
            most: c.u64()?,
            since: c.rest().to_vec(),
        },
        _ => Request::Cancel,
    };
    c.end()?;
    Ok(req)
}

pub fn write_event(w: &mut impl Write, e: &Event) -> io::Result<()> {
    let mut p = Vec::new();
    let kind = match e {
        Event::Hello { version } => {
            p.extend_from_slice(&version.to_le_bytes());
            HELLO
        }
        Event::Progress {
            entries,
            elapsed_ms,
            total,
        } => {
            p.extend_from_slice(&entries.to_le_bytes());
            p.extend_from_slice(&elapsed_ms.to_le_bytes());
            p.extend_from_slice(&total.to_le_bytes());
            PROGRESS
        }
        Event::Preview { rows } => {
            p.extend_from_slice(&(rows.len() as u32).to_le_bytes());
            for r in rows {
                p.push(match r.kind {
                    RowKind::Folder => 0,
                    RowKind::LooseFiles => 1,
                    RowKind::Other => 2,
                });
                put_str(&mut p, &r.name);
                p.extend_from_slice(&r.on_disk.to_le_bytes());
                p.extend_from_slice(&r.logical.to_le_bytes());
                p.extend_from_slice(&r.files.to_le_bytes());
                p.push(u8::from(r.done));
            }
            PREVIEW
        }
        Event::Done {
            skipped,
            skipped_total,
            damaged_records,
            snapshot,
        } => {
            p.reserve(snapshot.len() + 64);
            p.extend_from_slice(&(skipped.len() as u32).to_le_bytes());
            for s in skipped {
                put_path(&mut p, &s.path);
                put_str(&mut p, &s.reason);
            }
            p.extend_from_slice(&skipped_total.to_le_bytes());
            p.extend_from_slice(&damaged_records.to_le_bytes());
            p.extend_from_slice(snapshot);
            DONE
        }
        Event::Changes { changed } => {
            p.extend_from_slice(changed);
            CHANGED
        }
        Event::Failed { cancelled, message } => {
            p.push(u8::from(*cancelled));
            put_str(&mut p, message);
            FAILED
        }
    };
    frame(w, kind, &p)
}

pub fn read_event(r: &mut impl Read) -> Result<Event, ProtocolError> {
    let (kind, payload) = read_frame(r, |k| match k {
        HELLO | PROGRESS | FAILED | PREVIEW => Some(MAX_SMALL),
        DONE => Some(MAX_DONE),
        CHANGED => Some(MAX_CHANGES),
        _ => None,
    })?;
    let mut c = Cursor(&payload);
    let event = match kind {
        HELLO => Event::Hello { version: c.u16()? },
        PROGRESS => Event::Progress {
            entries: c.u64()?,
            elapsed_ms: c.u64()?,
            total: c.u64()?,
        },
        PREVIEW => {
            let n = c.u32()? as usize;
            if n > MAX_PREVIEW_ROWS {
                return Err(ProtocolError::Malformed("too many preview rows"));
            }
            let mut rows = Vec::with_capacity(n);
            for _ in 0..n {
                let kind = match c.u8()? {
                    0 => RowKind::Folder,
                    1 => RowKind::LooseFiles,
                    2 => RowKind::Other,
                    _ => return Err(ProtocolError::Malformed("preview row kind")),
                };
                rows.push(PreviewRow {
                    kind,
                    name: c.string()?,
                    on_disk: c.u64()?,
                    logical: c.u64()?,
                    files: c.u64()?,
                    done: c.flag()?,
                });
            }
            Event::Preview { rows }
        }
        DONE => {
            let n = c.u32()? as usize;
            let mut skipped = Vec::with_capacity(n.min(1024));
            for _ in 0..n {
                skipped.push(SkippedItem {
                    path: c.path()?,
                    reason: c.string()?,
                });
            }
            let skipped_total = c.u64()?;
            let damaged_records = c.u64()?;
            let snapshot = c.rest().to_vec();
            Event::Done {
                skipped,
                skipped_total,
                damaged_records,
                snapshot,
            }
        }
        CHANGED => Event::Changes {
            changed: c.rest().to_vec(),
        },
        _ => Event::Failed {
            cancelled: c.flag()?,
            message: c.string()?,
        },
    };
    c.end()?;
    Ok(event)
}

fn frame(w: &mut impl Write, kind: u8, payload: &[u8]) -> io::Result<()> {
    let mut head = [0u8; 9];
    head[..8].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    head[8] = kind;
    w.write_all(&head)?;
    w.write_all(payload)?;
    w.flush()
}

/// Reads one frame. `limit` gives the largest payload allowed for a kind, or None
/// if the kind is unknown. The length is checked before anything is allocated.
fn read_frame(
    r: &mut impl Read,
    limit: impl Fn(u8) -> Option<u64>,
) -> Result<(u8, Vec<u8>), ProtocolError> {
    let mut head = [0u8; 9];
    let mut got = 0;
    while got < head.len() {
        match r.read(&mut head[got..]) {
            Ok(0) if got == 0 => return Err(ProtocolError::Closed),
            Ok(0) => return Err(ProtocolError::Malformed("message cut short")),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe && got == 0 => {
                return Err(ProtocolError::Closed);
            }
            Err(e) => return Err(e.into()),
        }
    }
    let mut len = [0u8; 8];
    len.copy_from_slice(&head[..8]);
    let len = u64::from_le_bytes(len);
    let kind = head[8];
    let max = limit(kind).ok_or(ProtocolError::Malformed("unknown message kind"))?;
    if len > max {
        return Err(ProtocolError::TooLarge);
    }
    // Grows as data really arrives, so a lying length cannot force a huge allocation.
    let mut payload = Vec::new();
    r.take(len).read_to_end(&mut payload)?;
    if payload.len() as u64 != len {
        return Err(ProtocolError::Malformed("message cut short"));
    }
    Ok((kind, payload))
}

fn put_str(p: &mut Vec<u8>, s: &str) {
    p.extend_from_slice(&(s.len() as u32).to_le_bytes());
    p.extend_from_slice(s.as_bytes());
}

fn put_path(p: &mut Vec<u8>, path: &std::path::Path) {
    #[cfg(windows)]
    let units: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).collect();
    #[cfg(not(windows))]
    let units: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
    p.extend_from_slice(&(units.len() as u32).to_le_bytes());
    for u in units {
        p.extend_from_slice(&u.to_le_bytes());
    }
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ProtocolError> {
        if n > self.0.len() {
            return Err(ProtocolError::Malformed("field runs past the message"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.take(1)?[0])
    }
    fn flag(&mut self) -> Result<bool, ProtocolError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ProtocolError::Malformed("flag")),
        }
    }
    fn u16(&mut self) -> Result<u16, ProtocolError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, ProtocolError> {
        let mut a = [0u8; 4];
        a.copy_from_slice(self.take(4)?);
        Ok(u32::from_le_bytes(a))
    }
    fn u64(&mut self) -> Result<u64, ProtocolError> {
        let mut a = [0u8; 8];
        a.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(a))
    }
    fn string(&mut self) -> Result<String, ProtocolError> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec())
            .map_err(|_| ProtocolError::Malformed("text is not UTF-8"))
    }
    fn path(&mut self) -> Result<PathBuf, ProtocolError> {
        let n = self.u32()? as usize;
        let bytes = self.take(
            n.checked_mul(2)
                .ok_or(ProtocolError::Malformed("path length"))?,
        )?;
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        #[cfg(windows)]
        return Ok(
            <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&units).into(),
        );
        #[cfg(not(windows))]
        return Ok(String::from_utf16_lossy(&units).into());
    }
    fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }
    fn end(&self) -> Result<(), ProtocolError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(ProtocolError::Malformed("extra data at the end"))
        }
    }
}
