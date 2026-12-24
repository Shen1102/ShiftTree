//! The sunburst: rings of arcs, "smaller items" arcs, colours and the page's format.

use shifttree_core::{EntryId, EntryKind, RawEntry, SizeKind, Tree, TreeBuilder};
use treemap::{
    ARC_BYTES, Arc, ArcKind, Filter, Group, NO_PARENT, Options, RINGS_HEADER_BYTES, Rings,
    encode_rings, reclaimable, rings,
};

type Res = Result<(), Box<dyn std::error::Error>>;

/// (key, parent, name, Some((on disk, logical)) for files). The root's key is 1.
type Row<'a> = (u64, u64, &'a str, Option<(u64, u64)>);

fn tree(rows: &[Row]) -> Tree {
    let mut b = TreeBuilder::new("T:", 1);
    for &(key, parent, name, file) in rows {
        let (on_disk, logical) = file.unwrap_or((0, 0));
        b.push(RawEntry {
            key,
            parent,
            name: name.into(),
            kind: if file.is_some() {
                EntryKind::File
            } else {
                EntryKind::Folder
            },
            on_disk,
            logical,
            ..RawEntry::default()
        });
    }
    b.finish().unwrap_or_else(|e| unreachable!("{e}"))
}

/// games 8000 {a.pak 4000, b.mp4 2000, saves 2000 {c.sav, d.sav}}, docs 1500 {e.pdf}, f.txt 500
fn nested() -> Tree {
    tree(&[
        (2, 1, "games", None),
        (3, 2, "a.pak", Some((4000, 100))),
        (4, 2, "b.mp4", Some((2000, 9000))),
        (5, 2, "saves", None),
        (6, 5, "c.sav", Some((1000, 1000))),
        (7, 5, "d.sav", Some((1000, 1000))),
        (8, 1, "docs", None),
        (9, 8, "e.pdf", Some((1500, 1500))),
        (10, 1, "f.txt", Some((500, 500))),
    ])
}

fn opts(w: f32, h: f32) -> Options {
    Options {
        width: w,
        height: h,
        ..Options::default()
    }
}

fn find(t: &Tree, path: &[&str]) -> Result<EntryId, String> {
    path.iter().try_fold(t.root(), |at, name| {
        t.child_named(at, name).ok_or_else(|| (*name).to_string())
    })
}

fn arc_of<'a>(t: &Tree, r: &'a Rings, path: &[&str]) -> Result<&'a Arc, String> {
    let id = find(t, path)?.index();
    r.arcs
        .iter()
        .find(|a| a.id == id && a.kind != ArcKind::More)
        .ok_or_else(|| format!("no arc for {path:?}"))
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

#[test]
fn every_item_takes_its_share_of_the_turn_one_ring_per_level() -> Res {
    let t = nested();
    let r = rings(&t, t.root(), &opts(800.0, 600.0));
    assert_eq!(r.arcs.len(), 9, "{:#?}", r.arcs);
    assert_eq!(r.rings, 3);
    for (path, ring, start, end) in [
        (&["games"][..], 1, 0.0, 0.8),
        (&["docs"], 1, 0.8, 0.95),
        (&["f.txt"], 1, 0.95, 1.0),
        (&["games", "a.pak"], 2, 0.0, 0.4),
        (&["docs", "e.pdf"], 2, 0.8, 0.95),
        (&["games", "saves", "c.sav"], 3, 0.6, 0.7),
    ] {
        let a = arc_of(&t, &r, path)?;
        assert_eq!(a.ring, ring, "{path:?}");
        // Items of one size may come in either order.
        if path.len() < 3 {
            assert!(near(a.start, start) && near(a.end, end), "{path:?}: {a:?}");
        }
        assert!(near(a.end - a.start, end - start), "{path:?}: {a:?}");
    }
    let games = arc_of(&t, &r, &["games"])?;
    assert_eq!((games.kind, games.parent), (ArcKind::Folder, NO_PARENT));
    let a = arc_of(&t, &r, &["games", "a.pak"])?;
    assert_eq!(a.kind, ArcKind::File);
    assert_eq!(r.arcs[a.parent as usize].id, games.id);
    Ok(())
}

#[test]
fn arcs_of_a_ring_go_round_in_order_without_overlapping() {
    let t = nested();
    let r = rings(&t, t.root(), &opts(800.0, 600.0));
    for w in r.arcs.windows(2) {
        assert!(w[1].ring >= w[0].ring, "ring by ring");
        if w[1].ring == w[0].ring {
            assert!(w[1].start >= w[0].end - 1e-6, "{w:?}");
        }
    }
}

#[test]
fn the_rings_fill_the_view_and_leave_a_hole_for_the_folder() {
    let t = nested();
    let r = rings(&t, t.root(), &opts(800.0, 600.0));
    let outer = r.hole + r.width * f32::from(r.rings);
    assert!(outer <= 300.0 && outer > 285.0, "{outer}");
    assert!(r.hole >= 20.0, "{}", r.hole);
}

#[test]
fn small_items_become_one_arc_that_keeps_the_proportions() -> Res {
    let mut rows: Vec<Row> = vec![
        (2, 1, "big.iso", Some((900_000, 900_000))),
        (3, 1, "many", None),
    ];
    let names: Vec<String> = (0..1000).map(|i| format!("{i}.txt")).collect();
    for (i, n) in names.iter().enumerate() {
        rows.push((10 + i as u64, 3, n, Some((100, 100))));
    }
    let t = tree(&rows);
    let r = rings(&t, t.root(), &opts(600.0, 600.0));
    assert_eq!(r.arcs.len(), 3);
    let more = r.arcs.last().ok_or("no arc")?;
    let many = arc_of(&t, &r, &["many"])?;
    assert_eq!(
        (more.kind, more.id, more.count, more.size),
        (ArcKind::More, many.id, 1000, 100_000)
    );
    assert!(near(more.start, many.start) && near(more.end, many.end));
    assert_eq!(more.group, Group::TextData as u8);
    Ok(())
}

#[test]
fn a_deep_tree_stops_at_the_rings_that_fit() -> Res {
    let mut rows: Vec<Row> = (2..42).map(|k| (k, k - 1, "in", None)).collect();
    rows.push((99, 41, "deep.bin", Some((5000, 5000))));
    let t = tree(&rows);
    let big = rings(&t, t.root(), &opts(1200.0, 1200.0));
    let small = rings(&t, t.root(), &opts(300.0, 160.0));
    assert!(small.rings >= 2 && small.rings < big.rings);
    assert_eq!(big.arcs.len(), usize::from(big.rings));
    assert!(small.width >= 14.0, "{}", small.width);
    assert_eq!(big.arcs.last().ok_or("no arc")?.kind, ArcKind::Folder);
    Ok(())
}

#[test]
fn a_folder_is_coloured_by_the_file_type_that_fills_most_of_it() -> Res {
    // One video is the largest file, but the many small texts together are larger.
    let mut rows: Vec<Row> = vec![(2, 1, "mix", None), (3, 2, "film.mp4", Some((5000, 5000)))];
    rows.push((4, 2, "notes", None));
    let names: Vec<String> = (0..100).map(|i| format!("{i}.txt")).collect();
    for (i, n) in names.iter().enumerate() {
        rows.push((10 + i as u64, 4, n, Some((100, 100))));
    }
    let t = tree(&rows);
    let r = rings(&t, t.root(), &opts(600.0, 600.0));
    assert_eq!(arc_of(&t, &r, &["mix"])?.group, Group::TextData as u8);
    assert_eq!(
        arc_of(&t, &r, &["mix", "film.mp4"])?.group,
        Group::Video as u8
    );
    // By Logical Size the other way round in `nested`: b.mp4 is 9000 of 11100.
    let t = nested();
    let by = |by| {
        rings(
            &t,
            t.root(),
            &Options {
                by,
                ..opts(600.0, 600.0)
            },
        )
    };
    let (disk, logical) = (by(SizeKind::OnDisk), by(SizeKind::Logical));
    assert_eq!(
        arc_of(&t, &disk, &["games"])?.group,
        Group::GameAssets as u8
    );
    assert_eq!(arc_of(&t, &logical, &["games"])?.group, Group::Video as u8);
    Ok(())
}

#[test]
fn filters_rules_and_reclaimable_space_mark_arcs() -> Res {
    let t = nested();
    let filtered = rings(
        &t,
        t.root(),
        &Options {
            filter: Some(Filter::group(Group::Video)),
            ..opts(600.0, 600.0)
        },
    );
    assert!(arc_of(&t, &filtered, &["games", "b.mp4"])?.matched);
    let games = arc_of(&t, &filtered, &["games"])?;
    assert!(games.matched, "it holds one");
    assert_eq!(games.group, Group::Video as u8, "the type looked for");
    assert!(!arc_of(&t, &filtered, &["games", "a.pak"])?.matched);
    assert!(!arc_of(&t, &filtered, &["docs"])?.matched);

    let saves = find(&t, &["games", "saves"])?;
    let marked = rings(
        &t,
        t.root(),
        &Options {
            only: Some(vec![saves]),
            reclaim: Some(reclaimable(&t, &[saves]).into()),
            ..opts(600.0, 600.0)
        },
    );
    let c = arc_of(&t, &marked, &["games", "saves", "c.sav"])?;
    assert!(c.matched && c.reclaimable);
    let games = arc_of(&t, &marked, &["games"])?;
    assert!(games.matched && !games.reclaimable);
    Ok(())
}

#[test]
fn nothing_to_draw_gives_no_arcs() -> Res {
    let t = tree(&[(2, 1, "empty", None), (3, 1, "zero.txt", Some((0, 0)))]);
    assert!(rings(&t, t.root(), &opts(600.0, 600.0)).arcs.is_empty());
    let t = nested();
    assert!(rings(&t, t.root(), &opts(0.0, 600.0)).arcs.is_empty());
    let file = find(&t, &["f.txt"])?;
    assert!(rings(&t, file, &opts(600.0, 600.0)).arcs.is_empty());
    Ok(())
}

/// Byte offsets are pinned here and in app/src/lib/rings.ts; change both together.
#[test]
fn arcs_and_names_are_where_the_page_expects_them() -> Res {
    let t = nested();
    let r = rings(&t, t.root(), &opts(600.0, 600.0));
    let b = encode_rings(&t, &r);
    let u = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let f = |at: usize| f32::from_bits(u(at));
    assert_eq!((RINGS_HEADER_BYTES, ARC_BYTES), (24, 28));
    assert_eq!(&b[..4], b"SSB1");
    assert_eq!((u(4) as usize, u(12)), (r.arcs.len(), u32::from(r.rings)));
    assert_eq!((f(16), f(20)), (r.hole, r.width));
    for (i, a) in r.arcs.iter().enumerate() {
        let at = 24 + i * 28;
        assert_eq!((f(at), f(at + 4)), (a.start, a.end));
        assert_eq!((u(at + 8), u(at + 12)), (a.id, a.parent));
        assert_eq!((u(at + 16), f(at + 20)), (a.count, a.size as f32));
        assert_eq!((b[at + 24], b[at + 25]), (a.group, a.ring));
        let kind = match a.kind {
            ArcKind::File => 0,
            ArcKind::More => 1,
            ArcKind::Unknown => 2,
            ArcKind::Folder => 3,
        };
        assert_eq!((b[at + 26], b[at + 27]), (kind, 1));
    }
    // Names: (arc index u32, byte length u16, UTF-8), for arcs long enough to hold one.
    let mut at = 24 + r.arcs.len() * 28;
    let mut names = Vec::new();
    for _ in 0..u(8) {
        let len = usize::from(u16::from_le_bytes([b[at + 4], b[at + 5]]));
        let name = std::str::from_utf8(&b[at + 6..at + 6 + len])?;
        let id = t.entry(r.arcs[u(at) as usize].id).ok_or("id")?;
        assert_eq!(name, t.name(id));
        names.push(name.to_string());
        at += 6 + len;
    }
    assert_eq!(at, b.len());
    assert!(names.contains(&"games".to_string()));
    Ok(())
}
