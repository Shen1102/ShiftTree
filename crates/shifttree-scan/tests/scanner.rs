//! S2: the real Scanner program over a real pipe, through the launcher the app uses.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use scan_walk::RowKind;
use shifttree_core::SizeKind;
use shifttree_scan::client::{Launch, ScanError, Scanner, Update};
use shifttree_scan::protocol::Mode;

fn exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_shifttree-scan"))
}

/// A folder big enough that a Scan takes a few seconds and reports progress.
fn big_folder() -> &'static Path {
    Path::new(r"C:\Windows")
}

fn write(path: &Path, len: usize) -> std::io::Result<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(path, vec![0x5au8; len])
}

#[test]
fn the_scanner_returns_the_same_tree_as_scanning_in_the_app()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    let root = dir.path();
    write(&root.join(r"games\big.pak"), 300_000)?;
    write(&root.join(r"games\saves\one.sav"), 1_234)?;
    write(&root.join(r"photos\a.jpg"), 52_000)?;
    write(&root.join("readme.txt"), 10)?;
    std::fs::hard_link(
        root.join(r"games\big.pak"),
        root.join(r"photos\big-link.pak"),
    )?;

    let expected = scan_walk::walk(root, &scan_walk::WalkOptions::default())?;
    let got = Scanner::start(&exe(), Launch::Normal)?.scan(
        root,
        Mode::Walk,
        0,
        0,
        &AtomicBool::new(false),
        |_| {},
    )?;
    // Entry order differs between parallel runs, so compare what users see:
    // every path, its kind and both sizes, plus the Hardlink credit.
    let (g, e) = (&got.tree, &expected.tree);
    assert_eq!(g.len(), e.len());
    assert!(
        shifttree_core::compare(e, g).changes().is_empty(),
        "{:?}",
        shifttree_core::compare(e, g).changes()
    );
    for kind in [SizeKind::OnDisk, SizeKind::Logical] {
        assert_eq!(g.size(g.root(), kind), e.size(e.root(), kind));
    }
    let link = |t: &shifttree_core::Tree| {
        let photos = t.child_named(t.root(), "photos")?;
        let l = t.child_named(photos, "big-link.pak")?;
        Some((
            t.size(l, SizeKind::Logical),
            t.hardlink_primary(l).map(|p| t.path(p)),
        ))
    };
    assert_eq!(link(g), link(e));
    assert_eq!(
        link(g).map(|l| l.0),
        Some(0),
        "the link adds nothing; big.pak is credited"
    );
    assert_eq!(got.skipped_total, 0);
    Ok(())
}

#[test]
fn progress_arrives_while_the_scan_runs() -> Result<(), Box<dyn std::error::Error>> {
    let mut seen = Vec::new();
    let got = Scanner::start(&exe(), Launch::Normal)?.scan(
        big_folder(),
        Mode::Walk,
        0,
        0,
        &AtomicBool::new(false),
        |u| {
            if let Update::Progress(p) = u {
                seen.push(p.entries);
            }
        },
    )?;
    assert!(!seen.is_empty(), "no progress messages");
    assert!(
        seen.windows(2).all(|w| w[0] <= w[1]),
        "progress never goes backwards"
    );
    assert!(*seen.last().unwrap_or(&0) <= got.tree.len() as u64);
    assert!(got.tree.len() > 100_000);
    Ok(())
}

#[test]
fn cancel_stops_the_scan_quickly() -> Result<(), Box<dyn std::error::Error>> {
    let cancel = AtomicBool::new(false);
    let mut asked_at = None;
    let r = Scanner::start(&exe(), Launch::Normal)?.scan(
        big_folder(),
        Mode::Walk,
        0,
        0,
        &cancel,
        |_| {
            if asked_at.is_none() {
                asked_at = Some(Instant::now());
                cancel.store(true, Ordering::Relaxed);
            }
        },
    );
    assert!(
        matches!(r, Err(ScanError::Cancelled)),
        "{:?}",
        r.map(|o| o.tree.len())
    );
    let took = asked_at
        .map(|t| t.elapsed())
        .ok_or("no progress before the end")?;
    assert!(took < Duration::from_secs(3), "cancel took {took:?}");
    Ok(())
}

#[test]
fn a_scanner_that_dies_mid_scan_is_reported_not_waited_for()
-> Result<(), Box<dyn std::error::Error>> {
    let mut scanner = Scanner::start(&exe(), Launch::Normal)?;
    let pid = scanner.pid();
    let mut killed = false;
    let r = scanner.scan(
        big_folder(),
        Mode::Walk,
        0,
        0,
        &AtomicBool::new(false),
        |_| {
            if !killed {
                killed = true;
                let _ = std::process::Command::new("taskkill")
                    .args(["/F", "/PID", &pid.to_string()])
                    .output();
            }
        },
    );
    assert!(
        matches!(r, Err(ScanError::ScannerStopped)),
        "{:?}",
        r.map(|o| o.tree.len())
    );
    Ok(())
}

#[test]
fn a_folder_that_cannot_be_scanned_gives_a_clear_error() -> Result<(), Box<dyn std::error::Error>> {
    let r = Scanner::start(&exe(), Launch::Normal)?.scan(
        Path::new(r"D:\this folder does not exist 7f3a"),
        Mode::Walk,
        0,
        0,
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(
        matches!(&r, Err(ScanError::Failed(m)) if !m.is_empty()),
        "{:?}",
        r.map(|o| o.tree.len())
    );
    Ok(())
}

#[test]
fn fast_scan_without_admin_rights_says_so() -> Result<(), Box<dyn std::error::Error>> {
    if scan_ntfs::is_elevated() {
        eprintln!("skipped: these tests are running with admin rights");
        return Ok(());
    }
    let r = Scanner::start(&exe(), Launch::Normal)?.scan(
        Path::new(r"C:\"),
        Mode::Fast,
        0,
        0,
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(
        matches!(&r, Err(ScanError::Failed(m)) if m.contains("Fast Scan")),
        "{:?}",
        r.map(|o| o.tree.len())
    );
    Ok(())
}

#[test]
fn one_scanner_serves_several_scans() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    write(&dir.path().join("a.bin"), 1_000)?;
    let mut scanner = Scanner::start(&exe(), Launch::Normal)?;
    let first = scanner.scan(
        dir.path(),
        Mode::Walk,
        0,
        0,
        &AtomicBool::new(false),
        |_| {},
    )?;
    write(&dir.path().join("b.bin"), 2_000)?;
    let second = scanner.scan(
        dir.path(),
        Mode::Walk,
        0,
        0,
        &AtomicBool::new(false),
        |_| {},
    )?;
    assert_eq!(first.tree.size(first.tree.root(), SizeKind::Logical), 1_000);
    assert_eq!(
        second.tree.size(second.tree.root(), SizeKind::Logical),
        3_000
    );
    assert!(scanner.is_alive());
    Ok(())
}

#[test]
fn a_walk_scan_sends_previews_and_the_last_matches_the_result()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    for (i, folder) in ["music", "photos", "games"].iter().enumerate() {
        for f in 0..20 {
            write(
                &dir.path().join(folder).join(format!("{f}.bin")),
                (i + 1) * 3_000,
            )?;
        }
    }
    write(&dir.path().join("loose.bin"), 500)?;

    let mut previews = Vec::new();
    let got = Scanner::start(&exe(), Launch::Normal)?.scan(
        dir.path(),
        Mode::Walk,
        0,
        10,
        &AtomicBool::new(false),
        |u| {
            if let Update::Preview(rows) = u {
                previews.push(rows);
            }
        },
    )?;
    let last = previews.last().ok_or("no preview arrived")?;
    let t = &got.tree;
    let names: Vec<&str> = last
        .iter()
        .filter(|r| r.kind == RowKind::Folder)
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(names, ["games", "photos", "music"]);
    for r in last.iter().filter(|r| r.kind == RowKind::Folder) {
        let id = t.child_named(t.root(), &r.name).ok_or("missing")?;
        assert_eq!(r.on_disk, t.size(id, SizeKind::OnDisk), "{}", r.name);
        assert_eq!(r.files, 20);
        assert!(r.done);
    }
    assert!(
        last.iter()
            .any(|r| r.kind == RowKind::LooseFiles && r.files == 1)
    );
    Ok(())
}

#[test]
fn no_preview_is_sent_unless_asked_for() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    write(&dir.path().join(r"a\b.bin"), 100)?;
    let mut previews = 0;
    Scanner::start(&exe(), Launch::Normal)?.scan(
        dir.path(),
        Mode::Walk,
        0,
        0,
        &AtomicBool::new(false),
        |u| {
            if matches!(u, Update::Preview(_)) {
                previews += 1;
            }
        },
    )?;
    assert_eq!(previews, 0);
    Ok(())
}
