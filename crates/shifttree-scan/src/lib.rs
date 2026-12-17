//! The Scanner process (`shifttree-scan.exe`) and the app's side of talking to it.
//!
//! The app creates a protected pipe, starts the Scanner (elevated only for a Fast
//! Scan) and receives the finished Tree; a Scanner crash never takes the app down.

#[cfg(windows)]
pub mod client;
#[cfg(windows)]
pub mod pipe;
pub mod protocol;
