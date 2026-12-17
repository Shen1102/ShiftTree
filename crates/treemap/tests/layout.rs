//! T2: the nested layout, "smaller items" tiles and the tile cap.

use shifttree_core::{EntryKind, RawEntry, SizeKind, Tree, TreeBuilder};
use treemap::{Filter, Group, Layout, Options, Rect, TileKind, layout};

const ROOT: u64 = 1;

struct B {
    b: TreeBuilder,
    next: u64,
}

impl B {
    fn new() -> Self {
        Self {
            b: TreeBuilder::new("T:", ROOT),
            next: 100,
        }
    }
    fn folder(&mut self, parent: u64, name: &str) -> u64 {
        self.next += 1;
        self.b.push(RawEntry {
            key: self.next,
            parent,
            name: name.into(),
            kind: EntryKind::Folder,
            ..RawEntry::default()
        });
        self.next
    }
    fn file(&mut self, parent: u64, name: &str, on_disk: u64, logical: u64) {
        self.next += 1;
        self.b.push(RawEntry {
            key: self.next,
            parent,
            name: name.into(),
            kind: EntryKind::File,
            on_disk,
            logical,
            ..RawEntry::default()
        });
    }
    fn done(self) -> Tree {
        self.b.finish().unwrap_or_else(|e| unreachable!("{e}"))
    }
}

fn opts(w: f32, h: f32) -> Options {
    Options {
        width: w,
        height: h,
        ..Options::default()
    }
}

fn area(l: &Layout) -> f32 {
    l.tiles.iter().map(|t| t.rect.area()).sum()
}

fn inside(inner: Rect, outer: Rect) -> bool {
    let e = 1e-2;
    inner.x >= outer.x - e
        && inner.y >= outer.y - e
        && inner.x + inner.w <= outer.x + outer.w + e
        && inner.y + inner.h <= outer.y + outer.h + e
}

/// games\{a 4000, b 2000, saves\{c 1000, d 1000}}, docs\{e 1500}, f 500
fn nested() -> Tree {
    let mut b = B::new();
    let games = b.folder(ROOT, "games");
    b.file(games, "a.pak", 4000, 100);
    b.file(games, "b.pak", 2000, 9000);
    let saves = b.folder(games, "saves");
    b.file(saves, "c.sav", 1000, 1000);
    b.file(saves, "d.sav", 1000, 1000);
    let docs = b.folder(ROOT, "docs");
    b.file(docs, "e.pdf", 1500, 1500);
    b.file(ROOT, "f.txt", 500, 500);
    b.done()
}

#[test]
fn every_file_gets_a_tile_inside_its_folders_and_the_view_is_filled()
-> Result<(), Box<dyn std::error::Error>> {
    let t = nested();
    let l = layout(&t, t.root(), &opts(400.0, 300.0));
    assert_eq!(l.tiles.len(), 6, "{:#?}", l.tiles);
    assert!(l.tiles.iter().all(|x| x.kind == TileKind::File));
    assert!((area(&l) - 120_000.0).abs() < 1.0, "area {}", area(&l));
    for tile in &l.tiles {
        // Walk up the folder boxes: each holds the one below it.
        let mut rect = tile.rect;
        let mut p = tile.parent;
        while let Some(f) = l.folders.get(p as usize) {
            assert!(inside(rect, f.rect), "{rect:?} not in {:?}", f.rect);
            rect = f.rect;
            p = f.parent;
        }
        assert_eq!(
            rect,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 400.0,
                h: 300.0
            }
        );
    }
    // The tile for a.pak has 4000 / 10000 of the area.
    let a = t
        .child_named(t.child_named(t.root(), "games").ok_or("games")?, "a.pak")
        .ok_or("a")?;
    let tile = l
        .tiles
        .iter()
        .find(|x| x.id == a.index())
        .ok_or("no tile for a.pak")?;
    assert!((tile.rect.area() - 48_000.0).abs() < 1.0);
    assert_eq!(tile.depth, 2);
    Ok(())
}

#[test]
fn the_size_toggle_changes_the_layout() -> Result<(), Box<dyn std::error::Error>> {
    let t = nested();
    let disk = layout(&t, t.root(), &opts(400.0, 300.0));
    let logical = layout(
        &t,
        t.root(),
        &Options {
            by: SizeKind::Logical,
            ..opts(400.0, 300.0)
        },
    );
    let b = t
        .child_named(t.child_named(t.root(), "games").ok_or("games")?, "b.pak")
        .ok_or("b")?;
    let tile = |l: &Layout| {
        l.tiles
            .iter()
            .find(|x| x.id == b.index())
            .map(|x| x.rect.area())
    };
    // b.pak: 2000 of 10000 on disk; 9000 of 13100 logical.
    assert!((tile(&disk).ok_or("disk")? - 24_000.0).abs() < 1.0);
    assert!((tile(&logical).ok_or("logical")? - 9000.0 / 13100.0 * 120_000.0).abs() < 1.0);
    Ok(())
}

#[test]
fn tiles_too_small_to_see_become_one_smaller_items_tile() -> Result<(), Box<dyn std::error::Error>>
{
    let mut b = B::new();
    b.file(ROOT, "big.bin", 10_000_000, 10_000_000);
    for i in 0..10_000 {
        b.file(ROOT, &format!("tiny{i}.txt"), 1, 1);
    }
    let t = b.done();
    let l = layout(&t, t.root(), &opts(100.0, 100.0));
    assert_eq!(l.tiles.len(), 2, "{:#?}", l.tiles);
    let more = l
        .tiles
        .iter()
        .find(|x| x.kind == TileKind::More)
        .ok_or("no smaller-items tile")?;
    assert_eq!(more.count, 10_000);
    assert_eq!(more.size, 10_000);
    assert_eq!(
        more.id,
        t.root().index(),
        "it belongs to the folder it sits in"
    );
    assert!((more.rect.area() - 10_000.0 / 10_010_000.0 * 10_000.0).abs() < 0.01);
    assert!((area(&l) - 10_000.0).abs() < 0.1, "proportions are kept");
    Ok(())
}

#[test]
fn items_of_size_zero_get_no_tile() {
    let mut b = B::new();
    b.file(ROOT, "empty.txt", 0, 0);
    let _ = b.folder(ROOT, "empty folder");
    b.file(ROOT, "real.bin", 4096, 4096);
    let t = b.done();
    let l = layout(&t, t.root(), &opts(50.0, 50.0));
    assert_eq!(l.tiles.len(), 1);
    assert_eq!(
        t.name(t.entry(l.tiles[0].id).unwrap_or(t.root())),
        "real.bin"
    );
}

#[test]
fn an_empty_view_or_an_empty_folder_lays_out_nothing() {
    let t = nested();
    assert!(layout(&t, t.root(), &opts(0.0, 300.0)).tiles.is_empty());
    let t = B::new().done();
    assert!(layout(&t, t.root(), &opts(100.0, 100.0)).tiles.is_empty());
}

#[test]
fn unknown_space_is_its_own_kind_of_tile() -> Result<(), Box<dyn std::error::Error>> {
    let mut t = nested();
    t.add_unknown(20_000);
    let l = layout(&t, t.root(), &opts(400.0, 300.0));
    let u = l
        .tiles
        .iter()
        .find(|x| x.kind == TileKind::Unknown)
        .ok_or("no <Unknown> tile")?;
    assert!((u.rect.area() - 60_000.0).abs() < 1.0);
    assert_eq!(u.group, Group::Unknown as u8);
    Ok(())
}

#[test]
fn the_tile_cap_is_kept_by_merging_more() {
    let mut b = B::new();
    for f in 0..50 {
        let dir = b.folder(ROOT, &format!("d{f}"));
        for i in 0..200 {
            b.file(dir, &format!("{i}.bin"), 4096 * (1 + i % 7), 4096);
        }
    }
    let t = b.done();
    let l = layout(
        &t,
        t.root(),
        &Options {
            max_tiles: 1000,
            ..opts(1920.0, 1080.0)
        },
    );
    assert!(l.tiles.len() <= 1000, "{} tiles", l.tiles.len());
    assert!(l.tiles.iter().any(|x| x.kind == TileKind::More));
    assert!((area(&l) - 1920.0 * 1080.0).abs() < 1920.0 * 1080.0 * 1e-4);
}

#[test]
fn a_million_items_stay_under_the_default_cap() {
    let mut b = B::new();
    for f in 0..1000 {
        let dir = b.folder(ROOT, &format!("d{f}"));
        for i in 0..1000 {
            b.file(dir, &format!("{i}"), 4096 * (1 + (i * 7 + f) % 13), 4096);
        }
    }
    let t = b.done();
    let l = layout(&t, t.root(), &opts(1920.0, 1080.0));
    assert!(
        l.tiles.len() <= Options::default().max_tiles,
        "{} tiles",
        l.tiles.len()
    );
    assert!(!l.tiles.is_empty());
}

/// T4: with a filter, the tiles of matching files are marked, and a "smaller items"
/// tile is marked when any file it covers matches, however deep.
#[test]
fn a_filter_marks_matching_tiles() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = B::new();
    b.file(ROOT, "v.mp4", 4000, 4000);
    b.file(ROOT, "a.mp3", 4000, 4000);
    let small = b.folder(ROOT, "small");
    let deep = b.folder(small, "deep");
    b.file(deep, "x.mp4", 1, 1);
    let other = b.folder(ROOT, "other");
    for i in 0..2000 {
        b.file(small, &format!("t{i}.mp3"), 1, 1);
        b.file(other, &format!("u{i}.mp3"), 1, 1);
    }
    let t = b.done();
    let name = |id: u32| t.entry(id).map_or("", |e| t.name(e)).to_owned();

    let plain = layout(&t, t.root(), &opts(100.0, 100.0));
    assert!(
        plain.tiles.iter().all(|x| x.matched),
        "no filter: every tile is shown"
    );

    let o = Options {
        filter: Some(Filter::group(Group::Video)),
        ..opts(100.0, 100.0)
    };
    let l = layout(&t, t.root(), &o);
    let find = |n: &str| {
        l.tiles
            .iter()
            .find(|x| name(x.id) == n)
            .ok_or(format!("no tile {n}"))
    };
    assert!(find("v.mp4")?.matched);
    assert!(!find("a.mp3")?.matched);
    let small_more = l
        .tiles
        .iter()
        .find(|x| x.kind == TileKind::More && name(x.id) == "small")
        .ok_or("no smaller-items tile in small")?;
    assert!(small_more.matched, "it covers deep\\x.mp4");
    let other_more = l
        .tiles
        .iter()
        .find(|x| x.kind == TileKind::More && name(x.id) == "other")
        .ok_or("no smaller-items tile in other")?;
    assert!(!other_more.matched);
    Ok(())
}

/// Cleanup tab: showing only some Entries (a rule's Suggestions) marks them, all
/// inside them, and the folders holding them; nothing else.
#[test]
fn only_chosen_entries_are_marked() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = B::new();
    let web = b.folder(ROOT, "web");
    let nm = b.folder(web, "node_modules");
    let pkg = b.folder(nm, "pkg");
    b.file(pkg, "i.js", 3000, 3000);
    b.file(web, "app.js", 3000, 3000);
    let tmp = b.folder(ROOT, "tmp");
    b.file(tmp, "a.tmp", 3000, 3000);
    b.file(ROOT, "big.iso", 3000, 3000);
    let t = b.done();
    let id = |n: &str| (0..t.len() as u32).find(|&i| t.entry(i).is_some_and(|e| t.name(e) == n));
    let chosen = [id("node_modules").ok_or("nm")?, id("a.tmp").ok_or("tmp")?];
    let o = Options {
        only: Some(chosen.iter().filter_map(|&i| t.entry(i)).collect()),
        ..opts(100.0, 100.0)
    };
    let l = layout(&t, t.root(), &o);
    let matched = |n: &str| {
        l.tiles
            .iter()
            .find(|x| t.entry(x.id).is_some_and(|e| t.name(e) == n))
            .map(|x| x.matched)
            .ok_or(format!("no tile {n}"))
    };
    assert!(matched("i.js")?, "inside a chosen folder");
    assert!(matched("a.tmp")?);
    assert!(!matched("app.js")?);
    assert!(!matched("big.iso")?);
    Ok(())
}

#[test]
fn reclaimable_items_are_marked_for_hatching() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = B::new();
    let web = b.folder(ROOT, "web");
    let nm = b.folder(web, "node_modules");
    let pkg = b.folder(nm, "pkg");
    b.file(pkg, "i.js", 3000, 3000);
    for n in 0..400 {
        b.file(nm, &format!("tiny{n}.js"), 1, 1);
    }
    b.file(web, "app.js", 3000, 3000);
    b.file(ROOT, "big.iso", 3000, 3000);
    let t = b.done();
    let id = |n: &str| (0..t.len() as u32).find_map(|i| t.entry(i).filter(|&e| t.name(e) == n));
    let marks = treemap::reclaimable(&t, &[id("node_modules").ok_or("nm")?]);
    let o = Options {
        reclaim: Some(marks.into()),
        ..opts(100.0, 100.0)
    };
    let l = layout(&t, t.root(), &o);
    let tile = |n: &str| {
        l.tiles
            .iter()
            .find(|x| x.kind == TileKind::File && t.entry(x.id).is_some_and(|e| t.name(e) == n))
            .ok_or(format!("no tile {n}"))
    };
    assert!(tile("i.js")?.reclaimable, "inside a reclaimable folder");
    assert!(
        !tile("app.js")?.reclaimable,
        "next to it, in the same parent"
    );
    assert!(!tile("big.iso")?.reclaimable);
    assert!(tile("i.js")?.matched, "hatching is not a filter");
    let more = l
        .tiles
        .iter()
        .find(|x| x.kind == TileKind::More)
        .ok_or("no smaller-items tile")?;
    assert!(more.reclaimable, "the tiny files of node_modules");

    // Without the option nothing is hatched.
    let plain = layout(&t, t.root(), &opts(100.0, 100.0));
    assert!(plain.tiles.iter().all(|x| !x.reclaimable));

    // On the wire it is bit 1 of the matched byte.
    let bytes = treemap::encode(&t, &l);
    let i = l
        .tiles
        .iter()
        .position(|x| {
            x.kind == TileKind::File && t.entry(x.id).is_some_and(|e| t.name(e) == "i.js")
        })
        .ok_or("i.js")?;
    assert_eq!(
        bytes[treemap::HEADER_BYTES + i * treemap::TILE_BYTES + 47],
        0b11
    );
    let j = l
        .tiles
        .iter()
        .position(|x| t.entry(x.id).is_some_and(|e| t.name(e) == "big.iso"))
        .ok_or("iso")?;
    assert_eq!(
        bytes[treemap::HEADER_BYTES + j * treemap::TILE_BYTES + 47],
        0b01
    );
    Ok(())
}
