//! The protected pipe pair between the app (server) and the Scanner (client).
//!
//! Two one-way pipes, so the app can send Cancel while it is waiting for events
//! (a synchronous pipe handle cannot read and write at the same time):
//! `<name>-events` (Scanner → app) and `<name>-commands` (app → Scanner).
//!
//! Protection, because the Scanner may run as admin:
//! - the name has 128 random bits and the app must be the pipe's first instance,
//!   so no other program can create it first;
//! - only the current user may open it, and only from this machine;
//! - one connection only, and it must come from the process the app started.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE,
    GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_INBOUND,
    PIPE_ACCESS_OUTBOUND, ReadFile, WriteFile,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcessToken, WaitForSingleObject,
};

const SDDL_REVISION_1: u32 = 1;
const BUFFER: u32 = 1 << 20;

#[derive(Debug, thiserror::Error)]
pub enum PipeError {
    #[error("the scanner exited before it connected")]
    ScannerExited,
    #[error("a program other than the scanner (process {pid}) tried to connect")]
    UnexpectedClient { pid: u32 },
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// One end of a pipe. Closed when dropped.
#[derive(Debug)]
pub struct PipeEnd(HANDLE);

// SAFETY: a pipe handle may be used from any thread; each PipeEnd is used by one at a time.
unsafe impl Send for PipeEnd {}

impl Drop for PipeEnd {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed exactly once.
        unsafe { CloseHandle(self.0) };
    }
}

impl io::Read for PipeEnd {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut n = 0u32;
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `buf` is valid for `len` bytes; synchronous handle, no OVERLAPPED.
        if unsafe { ReadFile(self.0, buf.as_mut_ptr(), len, &mut n, std::ptr::null_mut()) } == 0 {
            // SAFETY: called right after the failing call.
            let e = unsafe { GetLastError() };
            if e == ERROR_BROKEN_PIPE {
                return Ok(0); // the other side closed: end of stream
            }
            return Err(io::Error::from_raw_os_error(e as i32));
        }
        Ok(n as usize)
    }
}

impl io::Write for PipeEnd {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut n = 0u32;
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `buf` is valid for `len` bytes; synchronous handle, no OVERLAPPED.
        if unsafe { WriteFile(self.0, buf.as_ptr(), len, &mut n, std::ptr::null_mut()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(n as usize)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The app's ends once the Scanner has connected.
#[derive(Debug)]
pub struct Connection {
    pub events: PipeEnd,
    pub commands: PipeEnd,
}

/// The app's side, created before the Scanner is started.
#[derive(Debug)]
pub struct PipeServer {
    name: String,
    events: PipeEnd,
    commands: PipeEnd,
}

impl PipeServer {
    pub fn create() -> io::Result<Self> {
        let mut random = [0u8; 16];
        // SAFETY: the buffer is valid for its length; the system RNG needs no algorithm handle.
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                random.as_mut_ptr(),
                random.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status != 0 {
            return Err(io::Error::other(format!(
                "no random numbers available (status {status:#x})"
            )));
        }
        let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let name = format!(r"\\.\pipe\shifttree-{hex}");
        let sd = SecurityDescriptor::from_sddl(&format!("D:P(A;;GRGW;;;{})", current_user_sid()?))?;
        let events = create_pipe(&format!("{name}-events"), PIPE_ACCESS_INBOUND, &sd)?;
        let commands = create_pipe(&format!("{name}-commands"), PIPE_ACCESS_OUTBOUND, &sd)?;
        Ok(Self {
            name,
            events,
            commands,
        })
    }

    /// The name to pass to the Scanner.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The pipe's access rules, in SDDL. For tests and diagnostics.
    pub fn access_rules(&self) -> io::Result<String> {
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: valid handle and out-pointer; `sd` is freed with LocalFree below.
        let e = unsafe {
            GetSecurityInfo(
                self.events.0,
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        if e != 0 {
            return Err(io::Error::from_raw_os_error(e as i32));
        }
        let sd = Local(sd);
        let mut s: *mut u16 = std::ptr::null_mut();
        // SAFETY: `sd.0` is a valid descriptor; `s` is freed with LocalFree.
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd.0,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut s,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let s = Local(s.cast());
        // SAFETY: the system returned a NUL-terminated string.
        Ok(unsafe { wide_to_string(s.0.cast()) })
    }

    /// Waits for the Scanner to connect. `process` is the started Scanner's process
    /// handle (as isize): if it exits first, this returns `ScannerExited` instead of
    /// waiting forever. A connection from any other process is refused.
    pub fn accept(self, expected_pid: u32, process: isize) -> Result<Connection, PipeError> {
        let connected = Arc::new(AtomicBool::new(false));
        let exited = Arc::new(AtomicBool::new(false));
        let watcher = {
            let (connected, exited) = (connected.clone(), exited.clone());
            let names = [
                format!("{}-events", self.name),
                format!("{}-commands", self.name),
            ];
            std::thread::spawn(move || {
                while !connected.load(Ordering::Acquire) {
                    // SAFETY: the handle is valid for the duration of accept (owned by the caller).
                    if unsafe { WaitForSingleObject(process as HANDLE, 50) } == WAIT_OBJECT_0 {
                        exited.store(true, Ordering::Release);
                        // Unblock ConnectNamedPipe by connecting ourselves; refused below.
                        for (n, access) in names.iter().zip([GENERIC_WRITE, GENERIC_READ]) {
                            drop(open_client(n, access));
                        }
                        return;
                    }
                }
            })
        };
        let result = (|| {
            for end in [&self.events, &self.commands] {
                wait_for_client(end)?;
                if exited.load(Ordering::Acquire) {
                    return Err(PipeError::ScannerExited);
                }
                let mut pid = 0u32;
                // SAFETY: valid server pipe handle and out-pointer.
                if unsafe { GetNamedPipeClientProcessId(end.0, &mut pid) } == 0 {
                    return Err(io::Error::last_os_error().into());
                }
                if pid != expected_pid {
                    return Err(PipeError::UnexpectedClient { pid });
                }
            }
            Ok(())
        })();
        connected.store(true, Ordering::Release);
        let _ = watcher.join();
        result?;
        Ok(Connection {
            events: self.events,
            commands: self.commands,
        })
    }
}

/// The Scanner's side: (events to write, commands to read).
pub fn connect(name: &str) -> io::Result<(PipeEnd, PipeEnd)> {
    let events = open_client(&format!("{name}-events"), GENERIC_WRITE)?;
    let commands = open_client(&format!("{name}-commands"), GENERIC_READ)?;
    Ok((events, commands))
}

/// The current user's SID, e.g. `S-1-5-21-…`.
pub fn current_user_sid() -> io::Result<String> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: pseudo-handle for this process; out-pointer is valid.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = PipeEnd(token); // closes the token on drop
    let mut buf = vec![0u64; 64]; // 512 bytes, aligned for TOKEN_USER
    let mut len = 0u32;
    // SAFETY: the buffer is valid for its byte length.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            buf.as_mut_ptr().cast(),
            (buf.len() * 8) as u32,
            &mut len,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: GetTokenInformation filled the buffer with a TOKEN_USER.
    let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut s: *mut u16 = std::ptr::null_mut();
    // SAFETY: `sid` points into `buf`, which is alive; `s` is freed with LocalFree.
    if unsafe { ConvertSidToStringSidW(sid, &mut s) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let s = Local(s.cast());
    // SAFETY: NUL-terminated string from the system.
    Ok(unsafe { wide_to_string(s.0.cast()) })
}

fn wait_for_client(end: &PipeEnd) -> Result<(), PipeError> {
    // SAFETY: valid server pipe handle; synchronous, no OVERLAPPED.
    if unsafe { ConnectNamedPipe(end.0, std::ptr::null_mut()) } == 0 {
        // SAFETY: called right after the failing call.
        let e = unsafe { GetLastError() };
        if e != ERROR_PIPE_CONNECTED {
            return Err(io::Error::from_raw_os_error(e as i32).into());
        }
    }
    Ok(())
}

fn create_pipe(name: &str, direction: u32, sd: &SecurityDescriptor) -> io::Result<PipeEnd> {
    let wide = to_wide(name);
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0.0,
        bInheritHandle: 0,
    };
    // SAFETY: NUL-terminated name and a valid SECURITY_ATTRIBUTES that outlive the call.
    let h = unsafe {
        CreateNamedPipeW(
            wide.as_ptr(),
            direction | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            BUFFER,
            BUFFER,
            0,
            &sa,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(PipeEnd(h))
}

fn open_client(name: &str, access: u32) -> io::Result<PipeEnd> {
    let wide = to_wide(name);
    // SAFETY: NUL-terminated name; default security; no template.
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            access,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(PipeEnd(h))
}

struct SecurityDescriptor(Local);

impl SecurityDescriptor {
    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let wide = to_wide(sddl);
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: NUL-terminated SDDL; `sd` is freed with LocalFree.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(Local(sd)))
    }
}

/// Memory the system allocated with LocalAlloc.
struct Local(*mut core::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: the pointer came from a system call that allocates with LocalAlloc.
        unsafe { LocalFree(self.0) };
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// # Safety
/// `p` must point to a NUL-terminated UTF-16 string.
unsafe fn wide_to_string(p: *const u16) -> String {
    let mut len = 0;
    // SAFETY: the caller guarantees a terminating NUL.
    while unsafe { *p.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` units were just read.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
}
