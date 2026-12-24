//! The Scanner process (`shifttree-scan.exe`) and the app's side of talking to it.
//!
//! The app creates a protected pipe, starts the Scanner (elevated only for a Fast
//! Scan) and receives the finished Tree; a Scanner crash never takes the app down.

#[cfg(windows)]
pub mod client;
#[cfg(windows)]
pub mod pipe;
pub mod protocol;

/// Why a folder could not be read, in a few plain words.
pub fn reason_text(e: &std::io::Error) -> String {
    match (e.kind(), e.raw_os_error()) {
        (std::io::ErrorKind::PermissionDenied, _) | (_, Some(5)) => "access denied".into(),
        (_, Some(32 | 33)) => "in use by another program".into(),
        (std::io::ErrorKind::NotFound, _) => "removed during the scan".into(),
        _ => e.to_string(),
    }
}
