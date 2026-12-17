//! F3: Fast Scan of a real drive equals a Walk Scan of the same folder.
//! Needs admin rights. From an admin terminal:
//!   cargo test -p scan-ntfs --release --test live -- --ignored --nocapture
#![cfg(windows)]

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Component, Path};
use std::process::Command;

use scan_ntfs::{FastOptions, fast_scan};
use scan_walk::{WalkOptions, walk};
use shifttree_core::{EntryId, SizeKind, Tree};

type R = Result<(), Box<dyn std::error::Error>>;

fn run(cmd: &str, args: &[&str]) -> R {
    let out = Command::new(cmd).args(args).output()?;
    if !out.status.success() {
        return Err(format!("{cmd} {args:?}: {}", String::from_utf8_lossy(&out.stdout)).into());
    }
    Ok(())
}

fn text(len: usize) -> Vec<u8> {
    b"ShiftTree compresses well. "
        .iter()
        .copied()
        .cycle()
        .take(len)
        .collect()
}

/// One of everything that is hard to measure.
fn build_fixture(root: &Path) -> R {
    let p = |s: &str| root.join(s);
    std::fs::write(p("tiny.txt"), b"lives inside its MFT record")?;
    std::fs::write(p("normal.bin"), vec![1u8; 100_000])?;
    std::fs::write(p("compressed.txt"), text(300_000))?;
    run("compact", &["/c", &p("compressed.txt").to_string_lossy()])?;
    std::fs::write(p("wof.txt"), text(1_080_000))?;
    run(
        "compact",
        &["/c", "/exe:xpress4k", &p("wof.txt").to_string_lossy()],
    )?;
    {
        let f = std::fs::File::create(p("sparse.bin"))?;
        drop(f);
        run(
            "fsutil",
            &["sparse", "setflag", &p("sparse.bin").to_string_lossy()],
        )?;
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(p("sparse.bin"))?;
        std::io::Write::write_all(&mut &f, &vec![9u8; 8192])?;
        f.set_len(50 << 20)?;
    }
    std::fs::write(p("streams.txt"), vec![2u8; 5_000])?;
    std::fs::write(p("streams.txt:extra"), vec![3u8; 50_000])?;
    std::fs::create_dir(p("links"))?;
    std::fs::write(p(r"links\original.bin"), vec![4u8; 20_000])?;
    for i in 0..300 {
        std::fs::hard_link(p(r"links\original.bin"), p(&format!(r"links\l{i:03}.bin")))?;
    }
    std::fs::create_dir(p("target-of-junction"))?;
    std::fs::write(p(r"target-of-junction\inside.bin"), vec![5u8; 7_000])?;
    run(
        "cmd",
        &[
            "/c",
            "mklink",
            "/J",
            &p("junction").to_string_lossy(),
            &p("target-of-junction").to_string_lossy(),
        ],
    )?;
    run(
        "cmd",
        &[
            "/c",
            "mklink",
            &p("symlink.txt").to_string_lossy(),
            &p("normal.bin").to_string_lossy(),
        ],
    )?;
    let mut deep = root.to_path_buf();
    for i in 0..10 {
        deep.push(format!("{i}-{}", "x".repeat(38)));
    }
    std::fs::create_dir_all(&deep)?;
    std::fs::write(deep.join("deep.bin"), vec![6u8; 3_000])?;
    let odd = OsString::from_wide(&[b'o' as u16, b'd' as u16, b'd' as u16, 0xD800]);
    std::fs::create_dir(root.join(&odd))?;
    std::fs::write(root.join(&odd).join(&odd), vec![7u8; 1_000])?;
    Ok(())
}

/// The Entry at `path` in a Tree whose root is that path's drive.
fn find(t: &Tree, path: &Path) -> Option<EntryId> {
    let mut id = t.root();
    for c in path.components() {
        if let Component::Normal(n) = c {
            let n = n.to_string_lossy();
            id = t.child_named(id, &n)?;
        }
    }
    Some(id)
}

/// Every difference between two subtrees: kind, sizes, children, Hardlink credit.
fn differences(a: &Tree, ai: EntryId, b: &Tree, bi: EntryId, at: &str, out: &mut Vec<String>) {
    for k in [SizeKind::Logical, SizeKind::OnDisk] {
        if a.size(ai, k) != b.size(bi, k) {
            out.push(format!(
                "{at}: {k:?} walk {} fast {}",
                a.size(ai, k),
                b.size(bi, k)
            ));
        }
    }
    if a.kind(ai) != b.kind(bi) {
        out.push(format!(
            "{at}: kind walk {:?} fast {:?}",
            a.kind(ai),
            b.kind(bi)
        ));
    }
    if a.hardlink_primary(ai).is_some() != b.hardlink_primary(bi).is_some() {
        out.push(format!("{at}: hardlink credit differs"));
    }
    let mut seen = 0;
    for ac in a.children(ai) {
        let name = a.name(ac);
        match b.children(bi).find(|&bc| b.name(bc) == name) {
            Some(bc) => {
                seen += 1;
                differences(a, ac, b, bc, &format!("{at}\\{name}"), out);
            }
            None => out.push(format!("{at}\\{name}: missing from Fast Scan")),
        }
    }
    for bc in b.children(bi) {
        if !a.children(ai).any(|ac| a.name(ac) == b.name(bc)) {
            out.push(format!("{at}\\{}: only in Fast Scan", b.name(bc)));
        }
    }
    let _ = seen;
}

#[test]
#[ignore = "needs admin rights; run from an admin terminal with --ignored"]
fn fast_scan_matches_walk_scan_on_every_hard_case() -> R {
    assert!(scan_ntfs::is_elevated(), "run this from an admin terminal");
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    build_fixture(dir.path())?;
    let walked = walk(dir.path(), &WalkOptions::default())?;
    assert!(walked.skipped.is_empty(), "{:?}", walked.skipped);

    let started = std::time::Instant::now();
    let fast = fast_scan(
        Path::new(&dir.path().to_string_lossy()[..3]),
        &FastOptions::default(),
    )?;
    eprintln!(
        "Fast Scan of the drive: {} entries in {:.2?}",
        fast.tree.len(),
        started.elapsed()
    );
    let here = find(&fast.tree, dir.path()).ok_or("the fixture folder is not in the Fast Scan")?;

    let mut diffs = Vec::new();
    differences(
        &walked.tree,
        walked.tree.root(),
        &fast.tree,
        here,
        ".",
        &mut diffs,
    );
    assert!(
        diffs.is_empty(),
        "{} differences:\n{}",
        diffs.len(),
        diffs.join("\n")
    );

    // The odd name keeps its exact form, so it can be opened.
    let odd = fast
        .tree
        .children(here)
        .find(|&c| fast.tree.name(c).starts_with("odd"))
        .ok_or("no odd folder")?;
    assert!(
        std::fs::metadata(fast.tree.os_path(odd)).is_ok(),
        "{:?}",
        fast.tree.os_path(odd)
    );
    Ok(())
}

#[test]
#[ignore = "needs admin rights; prints timings for every fixed NTFS drive"]
fn timings() -> R {
    assert!(scan_ntfs::is_elevated(), "run this from an admin terminal");
    for d in ["C:\\", "D:\\"] {
        if !Path::new(d).exists() {
            continue;
        }
        let t = std::time::Instant::now();
        let r = fast_scan(Path::new(d), &FastOptions::default())?;
        let fast = t.elapsed();
        let t = std::time::Instant::now();
        let w = walk(Path::new(d), &WalkOptions::default())?;
        eprintln!(
            "{d} Fast {:.2?} ({} entries, {} damaged records, {:.2} GiB) | Walk {:.2?} ({} entries, {:.2} GiB)",
            fast,
            r.tree.len(),
            r.damaged,
            r.tree.size(r.tree.root(), SizeKind::OnDisk) as f64 / (1u64 << 30) as f64,
            t.elapsed(),
            w.tree.len(),
            w.tree.size(w.tree.root(), SizeKind::OnDisk) as f64 / (1u64 << 30) as f64,
        );
    }
    Ok(())
}
