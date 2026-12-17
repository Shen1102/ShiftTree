//! T4: the binary format the page decodes. Byte offsets are pinned here and in
//! app/src/lib/treemap.ts; change both together.

use shifttree_core::{EntryKind, RawEntry, TreeBuilder};
use treemap::{FOLDER_BYTES, HEADER_BYTES, Options, TILE_BYTES, TileKind, encode, layout};

fn f32_at(b: &[u8], at: usize) -> f32 {
    f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

#[test]
fn tiles_folders_and_labels_are_where_the_page_expects_them()
-> Result<(), Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("T:", 1);
    b.push(RawEntry {
        key: 2,
        parent: 1,
        name: "games".into(),
        kind: EntryKind::Folder,
        ..RawEntry::default()
    });
    b.push(RawEntry {
        key: 3,
        parent: 2,
        name: "big.pak".into(),
        on_disk: 9000,
        logical: 9000,
        ..RawEntry::default()
    });
    b.push(RawEntry {
        key: 4,
        parent: 1,
        name: "tiny.txt".into(),
        on_disk: 1,
        logical: 1,
        ..RawEntry::default()
    });
    let t = b.finish()?;
    let l = layout(
        &t,
        t.root(),
        &Options {
            width: 200.0,
            height: 100.0,
            ..Options::default()
        },
    );
    let bytes = encode(&t, &l);

    assert_eq!((HEADER_BYTES, TILE_BYTES, FOLDER_BYTES), (16, 52, 24));
    assert_eq!(&bytes[..4], b"STM1");
    let (n, m, k) = (
        u32_at(&bytes, 4) as usize,
        u32_at(&bytes, 8) as usize,
        u32_at(&bytes, 12) as usize,
    );
    assert_eq!((n, m), (l.tiles.len(), l.folders.len()));

    for (i, tile) in l.tiles.iter().enumerate() {
        let at = HEADER_BYTES + i * TILE_BYTES;
        let r = tile.rect;
        assert_eq!(
            [
                f32_at(&bytes, at),
                f32_at(&bytes, at + 4),
                f32_at(&bytes, at + 8),
                f32_at(&bytes, at + 12)
            ],
            [r.x, r.y, r.w, r.h]
        );
        for (c, &v) in tile.cushion.iter().enumerate() {
            assert_eq!(f32_at(&bytes, at + 16 + c * 4), v);
        }
        assert_eq!(u32_at(&bytes, at + 32), tile.id);
        assert_eq!(u32_at(&bytes, at + 36), tile.parent);
        assert_eq!(u32_at(&bytes, at + 40), tile.count);
        assert_eq!(bytes[at + 44], tile.group);
        assert_eq!(bytes[at + 45], tile.depth);
        let kind = match tile.kind {
            TileKind::File => 0,
            TileKind::More => 1,
            TileKind::Unknown => 2,
        };
        assert_eq!(bytes[at + 46], kind);
        assert_eq!(bytes[at + 47], u8::from(tile.matched));
        assert_eq!(f32_at(&bytes, at + 48), tile.size as f32);
    }
    let folders = HEADER_BYTES + n * TILE_BYTES;
    for (i, f) in l.folders.iter().enumerate() {
        let at = folders + i * FOLDER_BYTES;
        assert_eq!(f32_at(&bytes, at + 8), f.rect.w);
        assert_eq!(u32_at(&bytes, at + 16), f.id);
        assert_eq!(u32_at(&bytes, at + 20), f.parent);
    }

    // Labels: (tile index u32, byte length u16, UTF-8 name), only for tiles big enough to hold one.
    let mut at = folders + m * FOLDER_BYTES;
    let mut names = Vec::new();
    for _ in 0..k {
        let tile = u32_at(&bytes, at) as usize;
        let len = u16::from_le_bytes([bytes[at + 4], bytes[at + 5]]) as usize;
        names.push((
            tile,
            std::str::from_utf8(&bytes[at + 6..at + 6 + len])?.to_string(),
        ));
        at += 6 + len;
    }
    assert_eq!(at, bytes.len(), "nothing after the labels");
    let big = l
        .tiles
        .iter()
        .position(|x| t.name(t.entry(x.id).unwrap_or(t.root())) == "big.pak")
        .ok_or("big")?;
    assert_eq!(
        names,
        [(big, "big.pak".to_string())],
        "tiny.txt is too small for a label"
    );
    Ok(())
}
