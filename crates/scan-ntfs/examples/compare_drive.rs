//! Admin-only: Walk Scan and Fast Scan of one drive, compared folder by folder.
//! Follows each difference down to the files that cause it.
//!   cargo run -p scan-ntfs --release --example compare_drive -- C:\
use std::path::Path;

use scan_ntfs::{FastOptions, fast_scan};
use scan_walk::{WalkOptions, walk};
use shifttree_core::{EntryId, EntryKind, SizeKind, Tree};

/// Differences smaller than this are not followed or shown.
const SHOWN: u64 = 1 << 20;
const MAX_LINES: usize = 200;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args().nth(1).unwrap_or_else(|| r"C:\".into());
    let root = Path::new(&root);
    eprintln!("Walk Scan of {} ...", root.display());
    let w = walk(root, &WalkOptions::default())?;
    eprintln!("Fast Scan of {} ...", root.display());
    let f = fast_scan(root, &FastOptions::default())?;
    let (wt, ft) = (&w.tree, &f.tree);

    for (label, k) in [
        ("Size on disk", SizeKind::OnDisk),
        ("Logical", SizeKind::Logical),
    ] {
        let (a, b) = (wt.size(wt.root(), k), ft.size(ft.root(), k));
        println!(
            "{label}: walk {} fast {} (fast - walk = {})",
            gib(a),
            gib(b),
            signed(b as i128 - a as i128)
        );
    }
    println!("Items: walk {} fast {}", wt.len(), ft.len());
    println!("Walk skipped {} folders:", w.skipped.len());
    for s in w.skipped.iter().take(20) {
        println!("  {} ({})", s.path.display(), s.reason);
    }
    for (label, k) in [
        ("Size on disk", SizeKind::OnDisk),
        ("Logical", SizeKind::Logical),
    ] {
        println!();
        println!(
            "== {label}: differences of 1 MiB or more (fast - walk), biggest {BRANCHES} per folder followed =="
        );
        let mut lines = 0;
        diff(wt, wt.root(), ft, ft.root(), "", k, &mut lines);
        if lines >= MAX_LINES {
            println!("... stopped after {MAX_LINES} lines");
        }
    }
    Ok(())
}

/// Children followed per folder, biggest difference first.
const BRANCHES: usize = 3;

fn diff(w: &Tree, wi: EntryId, f: &Tree, fi: EntryId, at: &str, k: SizeKind, lines: &mut usize) {
    let mut rows: Vec<(i128, String, Option<EntryId>, Option<EntryId>)> = Vec::new();
    for wc in w.children(wi) {
        let name = w.name(wc);
        let fc = f.child_named(fi, name);
        let d = fc.map_or(0, |c| f.size(c, k)) as i128 - w.size(wc, k) as i128;
        rows.push((d, name.to_owned(), Some(wc), fc));
    }
    for fc in f.children(fi) {
        if w.child_named(wi, f.name(fc)).is_none() {
            rows.push((f.size(fc, k) as i128, f.name(fc).to_owned(), None, Some(fc)));
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.0.abs()));
    for (d, name, wc, fc) in rows.into_iter().take(BRANCHES) {
        if d.unsigned_abs() < u128::from(SHOWN) || *lines >= MAX_LINES {
            break;
        }
        let path = format!("{at}\\{name}");
        *lines += 1;
        match (wc, fc) {
            (Some(a), Some(b))
                if w.kind(a) == EntryKind::Folder && f.kind(b) == EntryKind::Folder =>
            {
                println!(
                    "{}  {}  (walk {}, fast {}, files walk {} fast {})",
                    signed(d),
                    path,
                    gib(w.size(a, k)),
                    gib(f.size(b, k)),
                    w.file_count(a),
                    f.file_count(b)
                );
                diff(w, a, f, b, &path, k, lines);
            }
            (Some(a), Some(b)) => println!(
                "{}  {}  (walk {} / logical {}, fast {} / logical {}{}{})",
                signed(d),
                path,
                w.size(a, SizeKind::OnDisk),
                w.size(a, SizeKind::Logical),
                f.size(b, SizeKind::OnDisk),
                f.size(b, SizeKind::Logical),
                if w.hardlink_primary(a).is_some() || f.hardlink_primary(b).is_some() {
                    ", hardlink"
                } else {
                    ""
                },
                if w.is_cloud_placeholder(a) || f.is_cloud_placeholder(b) {
                    ", cloud"
                } else {
                    ""
                },
            ),
            (Some(a), None) => println!(
                "{}  {}  (only in Walk Scan, {} files)",
                signed(d),
                path,
                w.file_count(a)
            ),
            (None, Some(b)) => println!(
                "{}  {}  (only in Fast Scan, {} files)",
                signed(d),
                path,
                f.file_count(b)
            ),
            (None, None) => {}
        }
    }
}

fn gib(n: u64) -> String {
    format!("{:.2} GiB", n as f64 / (1u64 << 30) as f64)
}

fn signed(n: i128) -> String {
    let mib = n as f64 / (1u64 << 20) as f64;
    format!("{mib:+.1} MiB")
}
