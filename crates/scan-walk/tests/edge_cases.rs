mod common;

use common::{cluster_size, round_up, run, temp_root, write};
use scan_walk::{WalkOptions, walk};
use shifttree_core::SizeKind;

#[test]
fn hardlinked_files_are_counted_once() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    let root = dir.path();
    write(&root.join(r"a\original.bin"), 20_000)?;
    std::fs::create_dir_all(root.join("b"))?;
    std::fs::hard_link(root.join(r"a\original.bin"), root.join(r"b\link.bin"))?;
    let cluster = cluster_size(root)?;

    let t = walk(root, &WalkOptions::default())?.tree;
    assert_eq!(
        t.size(t.root(), SizeKind::OnDisk),
        round_up(20_000, cluster)
    );
    assert_eq!(t.size(t.root(), SizeKind::Logical), 20_000);
    let b = t.child_named(t.root(), "b").ok_or("no b")?;
    let link = t.child_named(b, "link.bin").ok_or("no link.bin")?;
    assert!(
        t.hardlink_primary(link).is_some(),
        "b\\link.bin sorts after a\\original.bin"
    );
    Ok(())
}

#[test]
fn compressed_files_take_less_space_on_disk_than_their_length()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    let file = dir.path().join("zeros.bin");
    std::fs::write(&file, vec![0u8; 1 << 20])?;
    run("compact", &["/c", "/q", file.to_str().ok_or("path")?])?;

    let t = walk(dir.path(), &WalkOptions::default())?.tree;
    let z = t.child_named(t.root(), "zeros.bin").ok_or("no zeros.bin")?;
    assert_eq!(t.size(z, SizeKind::Logical), 1 << 20);
    assert!(
        t.size(z, SizeKind::OnDisk) < (1 << 20) / 4,
        "on disk: {}",
        t.size(z, SizeKind::OnDisk)
    );
    Ok(())
}

#[test]
fn junctions_are_listed_but_not_followed() -> Result<(), Box<dyn std::error::Error>> {
    let outside = temp_root()?;
    write(&outside.path().join("big.bin"), 500_000)?;
    let dir = temp_root()?;
    write(&dir.path().join("small.bin"), 1_000)?;
    let link = dir.path().join("elsewhere");
    run(
        "cmd",
        &[
            "/c",
            "mklink",
            "/J",
            link.to_str().ok_or("path")?,
            outside.path().to_str().ok_or("path")?,
        ],
    )?;

    let t = walk(dir.path(), &WalkOptions::default())?.tree;
    assert_eq!(t.size(t.root(), SizeKind::Logical), 1_000);
    let j = t
        .child_named(t.root(), "elsewhere")
        .ok_or("junction not listed")?;
    assert_eq!(t.children(j).count(), 0);
    Ok(())
}

#[test]
fn folders_with_paths_longer_than_260_characters_are_scanned()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    // Ten 40-character folder names: the deepest path is well over 400 characters.
    let mut deep = dir.path().to_path_buf();
    for i in 0..10 {
        deep.push(format!("{i}-{}", "x".repeat(38)));
    }
    std::fs::create_dir_all(&deep)?; // Rust's std handles long paths itself
    std::fs::write(deep.join("deep.bin"), vec![7u8; 5_000])?;
    assert!(deep.as_os_str().len() > 400);

    let result = walk(dir.path(), &WalkOptions::default())?;
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
    assert_eq!(
        result.tree.size(result.tree.root(), SizeKind::Logical),
        5_000
    );
    assert_eq!(result.tree.file_count(result.tree.root()), 1);
    Ok(())
}

#[test]
fn wof_compressed_files_show_their_real_size_on_disk() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    let file = dir.path().join("system-style.txt");
    std::fs::write(&file, "ShiftTree compresses well. ".repeat(40_000))?;
    // `compact /exe` is how Windows stores CompactOS system files (WOF compression).
    let out = std::process::Command::new("compact")
        .args(["/c", "/exe:xpress4k"])
        .arg(&file)
        .output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    // Independent oracle: "1,080,000 total bytes of data are stored in 77,824 bytes."
    let stored: u64 = text
        .lines()
        .find(|l| l.contains("are stored in"))
        .and_then(|l| l.split("stored in").nth(1))
        .map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>())
        .ok_or("compact gave no size")?
        .parse()?;
    if stored == 0 {
        eprintln!("skipped: this Windows does not store files that way: {text}");
        return Ok(());
    }

    let t = walk(dir.path(), &WalkOptions::default())?.tree;
    let f = t
        .child_named(t.root(), "system-style.txt")
        .ok_or("no file")?;
    assert_eq!(t.size(f, SizeKind::Logical), 1_080_000);
    assert_eq!(t.size(f, SizeKind::OnDisk), stored);
    Ok(())
}

#[test]
fn names_that_are_not_valid_unicode_are_kept_exactly() -> Result<(), Box<dyn std::error::Error>> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    let dir = temp_root()?;
    // "bad" followed by an unpaired surrogate: legal on NTFS, not valid Unicode.
    let odd = OsString::from_wide(&[b'b' as u16, b'a' as u16, b'd' as u16, 0xD800]);
    let folder = dir.path().join(&odd);
    std::fs::create_dir(&folder)?;
    std::fs::write(folder.join(&odd), vec![1u8; 3_000])?;

    let t = walk(dir.path(), &WalkOptions::default())?.tree;
    assert_eq!(
        t.file_count(t.root()),
        1,
        "the folder's contents must be scanned"
    );
    assert_eq!(t.size(t.root(), SizeKind::Logical), 3_000);
    let f = t
        .children(t.root())
        .next()
        .and_then(|d| t.children(d).next())
        .ok_or("no file")?;
    assert_eq!(
        t.name(f),
        "bad\u{FFFD}",
        "display name marks the bad character"
    );
    let exact = t.os_path(f);
    assert_eq!(
        exact,
        folder.join(&odd),
        "exact path is the real one, usable to open or delete"
    );
    assert!(std::fs::metadata(&exact)?.is_file());
    Ok(())
}
