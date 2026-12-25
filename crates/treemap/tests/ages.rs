//! Space by how long ago files were last changed, and the filter to one such band.

use shifttree_core::{EntryKind, RawEntry, SizeKind, Tree, TreeBuilder, UNKNOWN};
use treemap::{Filter, Options, ages, largest, layout};

const DAY: u64 = 86_400;
/// Some time on a day in 2026.
const NOW: u64 = 1_790_000_000;

fn entry(key: u64, parent: u64, name: &str, size: u64, modified: u64) -> RawEntry {
    RawEntry {
        key,
        parent,
        name: name.into(),
        kind: EntryKind::File,
        on_disk: size,
        logical: size,
        modified: modified as u32,
        ..RawEntry::default()
    }
}

/// One file per band, the oldest in a folder that itself takes 5 bytes.
fn tree() -> Tree {
    let mut b = TreeBuilder::new("T:", 1);
    b.push(RawEntry {
        kind: EntryKind::Folder,
        ..entry(2, 1, "attic", 5, NOW)
    });
    b.push(entry(10, 1, "today.txt", 10, NOW));
    b.push(entry(11, 1, "future.txt", 1, NOW + 900 * DAY));
    b.push(entry(12, 1, "spring.txt", 20, NOW - 100 * DAY));
    b.push(entry(13, 1, "winter.txt", 30, NOW - 300 * DAY));
    b.push(entry(14, 1, "last.txt", 40, NOW - 500 * DAY));
    b.push(entry(15, 1, "three.txt", 50, NOW - 1100 * DAY));
    b.push(entry(16, 2, "old.iso", 700, NOW - 4000 * DAY));
    b.push(entry(17, 1, "undated.bin", 60, 0));
    let mut t = b.finish().unwrap_or_else(|e| unreachable!("{e}"));
    t.add_unknown(t.size(t.root(), SizeKind::OnDisk) + 100);
    t
}

#[test]
fn every_byte_is_in_one_band() {
    let t = tree();
    let a = ages(&t, t.root(), SizeKind::OnDisk, NOW);
    let got: Vec<(u64, u64)> = a.bands.iter().map(|b| (b.size, b.files)).collect();
    // The space nothing accounts for has no date, and is no file.
    let want = [
        (11, 2),
        (20, 1),
        (30, 1),
        (40, 1),
        (50, 1),
        (700, 1),
        (160, 1),
    ];
    assert_eq!(got, want);
    assert_eq!(a.folders, 5);
    let sum: u64 = got.iter().map(|b| b.0).sum();
    assert_eq!(sum + a.folders, t.size(t.root(), SizeKind::OnDisk));
}

#[test]
fn a_band_as_a_filter_shows_exactly_its_files() {
    let t = tree();
    let a = ages(&t, t.root(), SizeKind::OnDisk, NOW);
    for (i, band) in a.bands.iter().enumerate() {
        let f = Filter::age(i, NOW).unwrap_or_else(|| unreachable!("band {i}"));
        let files = largest(&t, t.root(), SizeKind::OnDisk, &f, 100);
        let size: u64 = files.iter().map(|&e| t.size(e, SizeKind::OnDisk)).sum();
        assert_eq!(size, band.size, "band {i}");
        let l = layout(
            &t,
            t.root(),
            &Options {
                width: 800.0,
                height: 600.0,
                filter: Some(f),
                ..Options::default()
            },
        );
        for tile in &l.tiles {
            let Some(e) = t.entry(tile.id) else {
                continue;
            };
            if t.kind(e) == EntryKind::File {
                assert_eq!(tile.matched, files.contains(&e), "band {i} {}", t.name(e));
            }
        }
    }
    assert!(Filter::age(a.bands.len(), NOW).is_none());
    assert!(t.children(t.root()).any(|e| t.name(e) == UNKNOWN));
}

#[test]
fn bands_stay_put_during_a_day() {
    let morning = NOW / DAY * DAY;
    for i in 0..7 {
        assert_eq!(Filter::age(i, morning), Filter::age(i, morning + DAY - 1));
    }
    assert_ne!(Filter::age(0, morning), Filter::age(0, morning + DAY));
}
