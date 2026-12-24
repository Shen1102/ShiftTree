//! T5: layout and file-type breakdown speed on a tree the size of D: (3.6M items)
//! at 1920 × 1080.
//! Run with `cargo run --release -p treemap --example speed`. Target: under 150 ms.

use std::time::Instant;

use shifttree_core::{EntryKind, RawEntry, SizeKind, TreeBuilder};
use treemap::{Filter, Group, Options, breakdown, encode, encode_rings, largest, layout, rings};

const EXTS: [&str; 10] = [
    "bin", "mp4", "jpg", "dll", "txt", "pak", "zip", "mp3", "rs", "pdf",
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("D:", 1);
    let mut key = 10u64;
    let mut seed = 0x2545_F491u32;
    let mut rand = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let folder = |b: &mut TreeBuilder, key: &mut u64, parent: u64, name: String| {
        *key += 1;
        b.push(RawEntry {
            key: *key,
            parent,
            name,
            kind: EntryKind::Folder,
            ..RawEntry::default()
        });
        *key
    };
    // 36 top folders × 100 sub-folders × 1000 files, sizes spread over 4 orders of magnitude.
    for top in 0..36 {
        let t = folder(&mut b, &mut key, 1, format!("top{top}"));
        for sub in 0..100 {
            let s = folder(&mut b, &mut key, t, format!("sub{sub}"));
            for f in 0..1000 {
                key += 1;
                let size = 4096 * u64::from(1 + rand() % 10_000);
                b.push(RawEntry {
                    key,
                    parent: s,
                    name: format!("file{f}.{}", EXTS[f % EXTS.len()]),
                    on_disk: size,
                    logical: size,
                    ..RawEntry::default()
                });
            }
        }
    }
    let started = Instant::now();
    let tree = b.finish()?;
    println!(
        "tree: {} items, built in {:?}",
        tree.len(),
        started.elapsed()
    );

    let opts = Options {
        width: 1920.0,
        height: 1080.0,
        ..Options::default()
    };
    // The whole drive, then zoomed into one top folder (many more visible tiles).
    let zoomed = tree.child_named(tree.root(), "top0").ok_or("top0")?;
    for (what, root, by) in [
        ("drive", tree.root(), SizeKind::OnDisk),
        ("drive", tree.root(), SizeKind::Logical),
        ("top0", zoomed, SizeKind::OnDisk),
    ] {
        let mut best = f64::MAX;
        let mut tiles = 0;
        let mut bytes = 0;
        for _ in 0..5 {
            let t = Instant::now();
            let l = layout(&tree, root, &Options { by, ..opts.clone() });
            let wire = encode(&tree, &l);
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
            tiles = l.tiles.len();
            bytes = wire.len();
        }
        println!(
            "{what} {by:?}: layout + encode {best:.1} ms (best of 5), {tiles} tiles, {:.1} MB",
            bytes as f64 / 1e6
        );
    }

    let video = Filter::group(Group::Video);
    let filtered = Options {
        filter: Some(video.clone()),
        ..opts.clone()
    };
    let time = |f: &mut dyn FnMut()| {
        let mut best = f64::MAX;
        for _ in 0..5 {
            let t = Instant::now();
            f();
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        best
    };
    let mut groups = 0;
    let ms = time(&mut || groups = breakdown(&tree, tree.root(), SizeKind::OnDisk).groups.len());
    println!("drive breakdown: {ms:.1} ms (best of 5), {groups} groups");
    let mut found = 0;
    let ms =
        time(&mut || found = largest(&tree, tree.root(), SizeKind::OnDisk, &video, 1000).len());
    println!("drive largest 1000 videos: {ms:.1} ms (best of 5), {found} files");
    let ms = time(&mut || {
        let l = layout(&tree, tree.root(), &filtered);
        let _ = encode(&tree, &l);
    });
    println!("drive filtered layout + encode: {ms:.1} ms (best of 5)");
    for _ in 0..3 {
        let started = Instant::now();
        let r = rings(&tree, tree.root(), &opts);
        let laid = started.elapsed();
        let bytes = encode_rings(&tree, &r);
        println!(
            "sunburst: {} arcs in {laid:?}, {} bytes, total {:?}",
            r.arcs.len(),
            bytes.len(),
            started.elapsed()
        );
    }
    Ok(())
}
