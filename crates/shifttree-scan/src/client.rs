//! The app's side: start the Scanner, send it one Scan, receive the Tree. Or ask it only
//! for what changed since.

use std::os::windows::io::IntoRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use scan_walk::collect::Changed;
use scan_walk::update::Position;
use shifttree_core::{Snapshot, Tree};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{GetProcessId, TerminateProcess, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};

use crate::pipe::{Connection, PipeError, PipeServer};
use crate::protocol::{self, Event, Mode, ProtocolError, Request, SkippedItem};

/// How long a Scanner gets to stop after Cancel before it is closed by force.
const CANCEL_GRACE: Duration = Duration::from_secs(2);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// Same rights as the app (Walk Scan).
    Normal,
    /// Asks Windows for admin rights (the UAC prompt). Used for Fast Scan.
    Elevated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub entries: u64,
    pub elapsed_ms: u64,
    /// What `entries` counts up to, when known (Fast Scan); else 0.
    pub total: u64,
}

/// What the Scanner reports while a Scan runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    Progress(Progress),
    /// Running totals per top-level folder (Walk Scan).
    Preview(Vec<scan_walk::PreviewRow>),
}

#[derive(Debug)]
pub struct Outcome {
    pub tree: Tree,
    /// Folders that could not be read (capped); `skipped_total` is the real count.
    pub skipped: Vec<SkippedItem>,
    pub skipped_total: u64,
    /// MFT records a Fast Scan had to skip (damaged or unreadable).
    pub damaged_records: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("Scan cancelled")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
    #[error("The scanner stopped unexpectedly")]
    ScannerStopped,
    #[error("Admin rights were not given, so a Fast Scan can't run")]
    ElevationDeclined,
    #[error("Could not start the scanner: {0}")]
    Start(String),
    #[error("The scanner sent a damaged result: {0}")]
    BadResult(String),
}

/// A started, connected Scanner. It is closed (by force if needed) when dropped.
pub struct Scanner {
    conn: Connection,
    process: Process,
}

impl Scanner {
    pub fn start(exe: &Path, launch: Launch) -> Result<Self, ScanError> {
        let server = PipeServer::create().map_err(|e| ScanError::Start(e.to_string()))?;
        let process = match launch {
            Launch::Normal => spawn_normal(exe, server.name())?,
            Launch::Elevated => spawn_elevated(exe, server.name())?,
        };
        let mut conn = server
            .accept(process.pid, process.handle as isize)
            .map_err(|e| match e {
                PipeError::ScannerExited => ScanError::Start("it closed before connecting".into()),
                e => ScanError::Start(e.to_string()),
            })?;
        match protocol::read_event(&mut conn.events) {
            Ok(Event::Hello { version }) if version == protocol::VERSION => {
                Ok(Self { conn, process })
            }
            Ok(Event::Hello { version }) => Err(ScanError::Start(format!(
                "it speaks version {version}, the app needs {}",
                protocol::VERSION
            ))),
            Ok(_) => Err(ScanError::Start("it did not say hello".into())),
            Err(e) => Err(ScanError::Start(e.to_string())),
        }
    }

    pub fn pid(&self) -> u32 {
        self.process.pid
    }

    /// Whether the Scanner is still running (it may be reused for another Scan).
    pub fn is_alive(&self) -> bool {
        // SAFETY: valid process handle; a zero timeout only polls.
        unsafe { WaitForSingleObject(self.process.handle, 0) != WAIT_OBJECT_0 }
    }

    /// Runs one Scan; the Scanner stays ready for the next. `cancel` may be set
    /// from another thread at any time. A preview comes every `preview_ms` (0: none).
    pub fn scan(
        &mut self,
        path: &Path,
        mode: Mode,
        threads: u32,
        preview_ms: u32,
        cancel: &AtomicBool,
        on_update: impl FnMut(Update),
    ) -> Result<Outcome, ScanError> {
        let request = Request::Scan {
            path: PathBuf::from(path),
            mode,
            threads,
            preview_ms,
        };
        match self.ask(&request, cancel, on_update)? {
            Event::Done {
                skipped,
                skipped_total,
                damaged_records,
                snapshot,
            } => {
                let snap = Snapshot::read_from(&mut snapshot.as_slice())
                    .map_err(|e| ScanError::BadResult(e.to_string()))?;
                Ok(Outcome {
                    tree: snap.tree,
                    skipped,
                    skipped_total,
                    damaged_records,
                })
            }
            _ => Err(ScanError::BadResult("not the answer to a scan".into())),
        }
    }

    /// What changed in `path` since a Scan, for `scan_walk::update::apply`. Fails if there
    /// are more than `most` changed folders, or anything else calls for a full Scan.
    pub fn changes(
        &mut self,
        path: &Path,
        since: &Position,
        most: usize,
        cancel: &AtomicBool,
    ) -> Result<Changed, ScanError> {
        let request = Request::Changes {
            path: PathBuf::from(path),
            since: since.to_bytes(),
            most: most as u64,
        };
        match self.ask(&request, cancel, |_| {})? {
            Event::Changes { changed } => Changed::from_bytes(&changed)
                .ok_or_else(|| ScanError::BadResult("damaged list of changes".into())),
            _ => Err(ScanError::BadResult("not the answer about changes".into())),
        }
    }

    /// Sends one request and returns the event that ends it.
    fn ask(
        &mut self,
        request: &Request,
        cancel: &AtomicBool,
        mut on_update: impl FnMut(Update),
    ) -> Result<Event, ScanError> {
        protocol::write_request(&mut self.conn.commands, request)
            .map_err(|_| ScanError::ScannerStopped)?;

        let done = AtomicBool::new(false);
        let cancel_sent = AtomicBool::new(false);
        let Connection { events, commands } = &mut self.conn;
        let process = &self.process;
        std::thread::scope(|s| {
            s.spawn(|| watch_for_cancel(cancel, &done, &cancel_sent, commands, process));
            let result = receive(events, &mut on_update, &cancel_sent);
            done.store(true, Ordering::Release);
            result
        })
    }
}

fn receive(
    events: &mut crate::pipe::PipeEnd,
    on_update: &mut impl FnMut(Update),
    cancel_sent: &AtomicBool,
) -> Result<Event, ScanError> {
    loop {
        match protocol::read_event(events) {
            Ok(Event::Progress {
                entries,
                elapsed_ms,
                total,
            }) => on_update(Update::Progress(Progress {
                entries,
                elapsed_ms,
                total,
            })),
            Ok(Event::Preview { rows }) => on_update(Update::Preview(rows)),
            Ok(end @ (Event::Done { .. } | Event::Changes { .. })) => return Ok(end),
            Ok(Event::Failed {
                cancelled: true, ..
            }) => return Err(ScanError::Cancelled),
            Ok(Event::Failed {
                cancelled: false,
                message,
            }) => return Err(ScanError::Failed(message)),
            Ok(Event::Hello { .. }) => return Err(ScanError::BadResult("unexpected hello".into())),
            Err(ProtocolError::Closed | ProtocolError::Io(_)) => {
                return Err(if cancel_sent.load(Ordering::Acquire) {
                    ScanError::Cancelled
                } else {
                    ScanError::ScannerStopped
                });
            }
            Err(e) => return Err(ScanError::BadResult(e.to_string())),
        }
    }
}

fn watch_for_cancel(
    cancel: &AtomicBool,
    done: &AtomicBool,
    cancel_sent: &AtomicBool,
    commands: &mut crate::pipe::PipeEnd,
    process: &Process,
) {
    while !done.load(Ordering::Acquire) {
        if cancel.load(Ordering::Relaxed) {
            cancel_sent.store(true, Ordering::Release);
            let _ = protocol::write_request(commands, &Request::Cancel);
            let deadline = Instant::now() + CANCEL_GRACE;
            while !done.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            if !done.load(Ordering::Acquire) {
                process.kill(); // closes the pipe, which ends `receive`
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn spawn_normal(exe: &Path, pipe: &str) -> Result<Process, ScanError> {
    let child = std::process::Command::new(exe)
        .args(["--pipe", pipe])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| ScanError::Start(format!("{}: {e}", exe.display())))?;
    let pid = child.id();
    Ok(Process {
        handle: child.into_raw_handle() as HANDLE,
        pid,
    })
}

fn spawn_elevated(exe: &Path, pipe: &str) -> Result<Process, ScanError> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
    let verb = wide("runas".as_ref());
    let file = wide(exe.as_os_str());
    let params = wide(format!("--pipe {pipe}").as_ref());
    // SAFETY: SHELLEXECUTEINFOW is plain data; all-zero is a valid starting value.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = 0; // SW_HIDE
    // SAFETY: all strings are NUL-terminated and outlive the call.
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            return Err(ScanError::ElevationDeclined);
        }
        return Err(ScanError::Start(e.to_string()));
    }
    if info.hProcess.is_null() {
        return Err(ScanError::Start("Windows gave no process handle".into()));
    }
    // SAFETY: valid process handle returned by ShellExecuteExW.
    let pid = unsafe { GetProcessId(info.hProcess) };
    Ok(Process {
        handle: info.hProcess,
        pid,
    })
}

/// An owned process handle. Dropping it waits briefly for the process to end,
/// then ends it by force, so no Scanner is ever left behind.
struct Process {
    handle: HANDLE,
    pid: u32,
}

// SAFETY: process handles may be used from any thread.
unsafe impl Send for Process {}
unsafe impl Sync for Process {}

impl Process {
    fn kill(&self) {
        // SAFETY: valid process handle with terminate rights (we created the process).
        unsafe { TerminateProcess(self.handle, 1) };
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: valid handle, closed exactly once.
        unsafe {
            if WaitForSingleObject(self.handle, CANCEL_GRACE.as_millis() as u32) != WAIT_OBJECT_0 {
                TerminateProcess(self.handle, 1);
            }
            CloseHandle(self.handle);
        }
    }
}
