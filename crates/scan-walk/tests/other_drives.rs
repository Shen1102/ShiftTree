//! Places that are not a local NTFS drive.
#![cfg(windows)]

mod common;

use common::{cluster_size, round_up, temp_root, write};
use scan_walk::{WalkOptions, sys, update::Position, walk};
use shifttree_core::{SizeKind, compare};

type Res = Result<(), Box<dyn std::error::Error>>;

/// Through the share Windows makes of every drive, where that is allowed.
#[test]
fn a_scan_through_a_network_share_finds_the_same() -> Res {
    let dir = temp_root()?;
    let root = dir.path().canonicalize()?;
    let local = root
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_owned();
    let share = format!(r"\\localhost\{}$\{}", &local[..1], &local[3..]);
    let share = std::path::Path::new(&share);
    for i in 0..40u32 {
        write(&root.join(format!(r"{}\{i}.bin", i % 7)), i as usize * 900)?;
    }
    std::fs::hard_link(root.join(r"1\8.bin"), root.join(r"2\link.bin"))?;
    if std::fs::read_dir(share).is_err() {
        eprintln!("skipped: {} can't be read", share.display());
        return Ok(());
    }
    let near = walk(&root, &WalkOptions::default())?.tree;
    let far = walk(share, &WalkOptions::default())?.tree;
    assert_eq!(near.len(), far.len());
    assert_eq!(far.hardlink_identities().count(), 1);
    assert!(compare(&near, &far).changes().is_empty());
    assert!(sys::is_remote(share) && !sys::is_remote(&root));
    assert_eq!(sys::used_space(share), None, "it is of the whole disk");
    assert!(sys::used_space(&root).is_some());
    assert!(Position::now(share).is_none());
    Ok(())
}

fn output(program: &str, args: &[&str]) -> Result<String, Box<dyn std::error::Error>> {
    let out = std::process::Command::new(program).args(args).output()?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// e.g. `ReFS`, for `T:\`.
fn file_system(drive: &str) -> Result<String, Box<dyn std::error::Error>> {
    let ask = format!("(Get-Volume -DriveLetter {}).FileSystem", &drive[..1]);
    output("powershell", &["-NoProfile", "-Command", &ask])
}

/// Which clusters a file is in, as Windows tells it.
fn extents(file: &std::path::Path) -> Result<String, Box<dyn std::error::Error>> {
    let file = file.display().to_string();
    output("fsutil", &["file", "queryextents", &file])
}

/// exFAT, FAT32 and ReFS drives to test on, e.g. `SHIFTTREE_TEST_DRIVES=X:\;Y:\`. GitHub's
/// check makes some; elsewhere there are usually none, and the test is skipped.
#[test]
fn sizes_are_right_on_other_file_systems() -> Res {
    let Ok(drives) = std::env::var("SHIFTTREE_TEST_DRIVES") else {
        eprintln!("skipped: SHIFTTREE_TEST_DRIVES is not set");
        return Ok(());
    };
    let mut wrong = Vec::new();
    for drive in drives.split(';') {
        let dir = tempfile::tempdir_in(drive)?;
        let root = dir.path();
        let cluster = cluster_size(root)?;
        let sizes = [1, 700, 5000, 100_000, 3_000_000];
        for (i, &size) in sizes.iter().enumerate() {
            write(&root.join(format!(r"sub{i}\deep\{size}.bin")), size)?;
        }
        std::fs::write(root.join("empty"), "")?;
        let r = walk(root, &WalkOptions::default())?;
        let t = &r.tree;
        assert!(r.skipped.is_empty(), "{drive} {:?}", r.skipped);
        assert_eq!(t.file_count(t.root()), sizes.len() as u64 + 1, "{drive}");
        for (i, &size) in sizes.iter().enumerate() {
            let sub = t
                .child_named(t.root(), &format!("sub{i}"))
                .ok_or("no sub")?;
            let size = size as u64;
            assert_eq!(t.size(sub, SizeKind::Logical), size, "{drive}");
            let on_disk = t.size(sub, SizeKind::OnDisk);
            let file = root.join(format!(r"sub{i}\deep\{size}.bin"));
            // ReFS keeps small files outside of clusters, and Windows then says how many
            // bytes that takes. There, what it says of the single file is right.
            let small = on_disk < cluster && size < cluster && file_system(drive)? == "ReFS";
            let right = if small {
                sys::compressed_size(&file).ok_or("no size")?
            } else {
                round_up(size, cluster)
            };
            let line = format!("{drive} {size} bytes: {on_disk} on disk, {right} expected");
            eprintln!("{line}");
            if small {
                eprintln!("  {}", extents(&file)?);
            }
            if on_disk != right {
                wrong.push(line);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}
