//! S1: the messages between the app and the Scanner.

use std::path::PathBuf;

use scan_walk::{PreviewRow, RowKind};
use shifttree_scan::protocol::{
    Event, MAX_PREVIEW_ROWS, Mode, ProtocolError, Request, SkippedItem, read_event, read_request,
    write_event, write_request,
};

fn row(name: &str, kind: RowKind, done: bool) -> PreviewRow {
    PreviewRow {
        name: name.into(),
        kind,
        on_disk: 381_000_000_000,
        logical: 380_500_000_000,
        files: 208_302,
        done,
    }
}

fn round_trip_event(e: &Event) -> Result<Event, ProtocolError> {
    let mut buf = Vec::new();
    write_event(&mut buf, e)?;
    read_event(&mut buf.as_slice())
}

#[test]
fn every_request_survives_the_trip() -> Result<(), ProtocolError> {
    let requests = [
        Request::Scan {
            path: PathBuf::from(r"D:\Games\Ünïcode 名前"),
            mode: Mode::Walk,
            threads: 0,
            preview_ms: 1000,
        },
        Request::Scan {
            path: PathBuf::from(r"C:\"),
            mode: Mode::Fast,
            threads: 12,
            preview_ms: 0,
        },
        Request::Changes {
            path: PathBuf::from(r"C:\"),
            since: vec![1, 2, 3],
            most: 200_000,
        },
        Request::Cancel,
    ];
    for r in requests {
        let mut buf = Vec::new();
        write_request(&mut buf, &r)?;
        assert_eq!(read_request(&mut buf.as_slice())?, r);
    }
    Ok(())
}

#[test]
fn every_event_survives_the_trip() -> Result<(), ProtocolError> {
    let events = [
        Event::Hello { version: 1 },
        Event::Progress {
            entries: 4_017_944,
            elapsed_ms: 6_880,
            total: 4_194_304,
        },
        Event::Preview {
            rows: vec![
                row("SteamLibrary", RowKind::Folder, false),
                row("Ünïcode 名前", RowKind::Folder, true),
                row("", RowKind::LooseFiles, true),
                row("", RowKind::Other, false),
            ],
        },
        Event::Preview { rows: Vec::new() },
        Event::Done {
            skipped: vec![SkippedItem {
                path: PathBuf::from(r"D:\System Volume Information"),
                reason: "access denied".into(),
            }],
            skipped_total: 3,
            damaged_records: 2,
            snapshot: vec![1, 2, 3, 4, 5],
        },
        Event::Changes {
            changed: vec![9, 8, 7],
        },
        Event::Failed {
            cancelled: true,
            message: "Scan cancelled".into(),
        },
        Event::Failed {
            cancelled: false,
            message: "Fast Scan needs NTFS".into(),
        },
    ];
    for e in events {
        assert_eq!(round_trip_event(&e)?, e);
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn paths_that_are_not_valid_unicode_are_sent_exactly() -> Result<(), ProtocolError> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    let odd = PathBuf::from(OsString::from_wide(&[
        b'D' as u16,
        b':' as u16,
        b'\\' as u16,
        0xD800,
    ]));
    let r = Request::Scan {
        path: odd,
        mode: Mode::Walk,
        threads: 0,
        preview_ms: 0,
    };
    let mut buf = Vec::new();
    write_request(&mut buf, &r)?;
    assert_eq!(read_request(&mut buf.as_slice())?, r);
    Ok(())
}

#[test]
fn several_messages_in_a_row_are_read_one_at_a_time() -> Result<(), ProtocolError> {
    let mut buf = Vec::new();
    write_event(&mut buf, &Event::Hello { version: 1 })?;
    write_event(
        &mut buf,
        &Event::Progress {
            entries: 5,
            elapsed_ms: 1,
            total: 0,
        },
    )?;
    let mut r = buf.as_slice();
    assert_eq!(read_event(&mut r)?, Event::Hello { version: 1 });
    assert_eq!(
        read_event(&mut r)?,
        Event::Progress {
            entries: 5,
            elapsed_ms: 1,
            total: 0,
        }
    );
    assert!(
        matches!(read_event(&mut r), Err(ProtocolError::Closed)),
        "clean end of stream"
    );
    Ok(())
}

#[test]
fn a_message_cut_short_is_an_error_not_a_crash() -> Result<(), ProtocolError> {
    let mut buf = Vec::new();
    write_event(
        &mut buf,
        &Event::Failed {
            cancelled: false,
            message: "x".repeat(100),
        },
    )?;
    for cut in 1..buf.len() {
        let r = read_event(&mut &buf[..cut]);
        assert!(
            matches!(r, Err(ProtocolError::Malformed(_))),
            "cut at {cut}: {r:?}"
        );
    }
    Ok(())
}

#[test]
fn an_oversized_small_message_is_refused_before_reading_it() {
    // A Progress message claiming to be 1 GiB long.
    let mut buf = Vec::new();
    buf.extend_from_slice(&(1u64 << 30).to_le_bytes());
    buf.push(2);
    assert!(matches!(
        read_event(&mut buf.as_slice()),
        Err(ProtocolError::TooLarge)
    ));
}

#[test]
fn garbage_never_panics() {
    // Simple deterministic pseudo-random bytes; every result must be Ok or Err.
    let mut x: u64 = 0x2545_F491_4F6C_DD1D;
    for len in 0..2_000usize {
        let bytes: Vec<u8> = (0..len % 97)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect();
        let _ = read_event(&mut bytes.as_slice());
        let _ = read_request(&mut bytes.as_slice());
    }
}

#[test]
fn unknown_message_kinds_are_refused() {
    let mut buf = Vec::new();
    buf.extend_from_slice(&1u64.to_le_bytes());
    buf.push(0xEE);
    assert!(matches!(
        read_event(&mut buf.as_slice()),
        Err(ProtocolError::Malformed(_))
    ));
    assert!(matches!(
        read_request(&mut buf.as_slice()),
        Err(ProtocolError::Malformed(_))
    ));
}

#[test]
fn a_preview_with_too_many_rows_is_refused() {
    let rows = (0..=MAX_PREVIEW_ROWS)
        .map(|i| row(&format!("f{i}"), RowKind::Folder, true))
        .collect();
    let mut buf = Vec::new();
    assert!(write_event(&mut buf, &Event::Preview { rows }).is_ok());
    assert!(matches!(
        read_event(&mut buf.as_slice()),
        Err(ProtocolError::Malformed(_))
    ));
}
