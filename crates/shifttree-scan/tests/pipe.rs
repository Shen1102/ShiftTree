//! S3: the pipe between the app and the Scanner is closed to everyone else.
#![cfg(windows)]

use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;

use shifttree_scan::pipe::{PipeError, PipeServer, connect};

fn this_process() -> (u32, isize) {
    // A handle that never signals "exited" while the test runs.
    (std::process::id(), -1) // GetCurrentProcess() pseudo-handle
}

#[test]
fn the_expected_scanner_connects_and_both_directions_work() -> Result<(), Box<dyn std::error::Error>>
{
    let server = PipeServer::create()?;
    let name = server.name().to_string();
    let client = std::thread::spawn(move || -> std::io::Result<String> {
        let (mut events, mut commands) = connect(&name)?;
        events.write_all(b"hello app")?;
        let mut buf = [0u8; 11];
        commands.read_exact(&mut buf)?;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    });
    let (pid, handle) = this_process();
    let mut conn = server.accept(pid, handle)?;
    let mut got = [0u8; 9];
    conn.events.read_exact(&mut got)?;
    assert_eq!(&got, b"hello app");
    conn.commands.write_all(b"hello scanr")?;
    assert_eq!(
        client.join().map_err(|_| "client panicked")??,
        "hello scanr"
    );
    Ok(())
}

#[test]
fn a_second_program_cannot_connect_once_the_scanner_has() -> Result<(), Box<dyn std::error::Error>>
{
    let server = PipeServer::create()?;
    let name = server.name().to_string();
    let n2 = name.clone();
    let first = std::thread::spawn(move || connect(&n2));
    let (pid, handle) = this_process();
    let _conn = server.accept(pid, handle)?;
    let _first = first.join().map_err(|_| "client panicked")??;
    assert!(connect(&name).is_err(), "a second client must be refused");
    Ok(())
}

#[test]
fn a_client_that_is_not_the_started_scanner_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    let server = PipeServer::create()?;
    let name = server.name().to_string();
    let intruder = std::thread::spawn(move || connect(&name));
    let (_, handle) = this_process();
    let not_us = std::process::id().wrapping_add(4);
    let r = server.accept(not_us, handle);
    assert!(
        matches!(r, Err(PipeError::UnexpectedClient { .. })),
        "{r:?}"
    );
    let _ = intruder.join();
    Ok(())
}

#[test]
fn a_scanner_that_exits_before_connecting_is_reported_not_waited_for()
-> Result<(), Box<dyn std::error::Error>> {
    let server = PipeServer::create()?;
    let mut child = std::process::Command::new("cmd")
        .args(["/c", "exit", "3"])
        .spawn()?;
    let started = std::time::Instant::now();
    let r = server.accept(child.id(), child.as_raw_handle() as isize);
    assert!(matches!(r, Err(PipeError::ScannerExited)), "{r:?}");
    assert!(started.elapsed().as_secs() < 5);
    let _ = child.wait();
    Ok(())
}

#[test]
fn only_the_current_user_is_allowed_on_the_pipe() -> Result<(), Box<dyn std::error::Error>> {
    let server = PipeServer::create()?;
    let sddl = server.access_rules()?;
    let me = shifttree_scan::pipe::current_user_sid()?;
    // SDDL has a short name for the built-in Administrator account.
    let me = if me.ends_with("-500") {
        "LA".into()
    } else {
        me
    };
    // Protected DACL (nothing inherited) with exactly one allow rule, for this user.
    // 0x12019f = FILE_GENERIC_READ | FILE_GENERIC_WRITE: no delete, no changing permissions.
    assert_eq!(sddl, format!("D:P(A;;0x12019f;;;{me})"), "{sddl}");
    Ok(())
}

#[test]
fn pipe_names_are_unguessable() -> Result<(), Box<dyn std::error::Error>> {
    let a = PipeServer::create()?;
    let b = PipeServer::create()?;
    assert_ne!(a.name(), b.name());
    assert!(
        a.name().len() >= r"\\.\pipe\shifttree-".len() + 32,
        "{}",
        a.name()
    );
    Ok(())
}
