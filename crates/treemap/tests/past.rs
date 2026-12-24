//! The map of a folder as an earlier Scan had it, for moving to how it is now.

use shifttree_core::{EntryKind, RawEntry, Tree, TreeBuilder};
use treemap::{FOLDER_BYTES, HEADER_BYTES, Options, TILE_BYTES, encode, encode_past, layout};

type Res = Result<(), Box<dyn std::error::Error>>;

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// (key, parent, name, size); size 0 is a folder. The root's key is 1.
fn tree(items: &[(u64, u64, &str, u64)]) -> Result<Tree, Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("T:", 1);
    for &(key, parent, name, size) in items {
        b.push(RawEntry {
            key,
            parent,
            name: name.into(),
            kind: if size == 0 {
                EntryKind::Folder
            } else {
                EntryKind::File
            },
            on_disk: size,
            logical: size,
            ..RawEntry::default()
        });
    }
    Ok(b.finish()?)
}

fn opts() -> Options {
    Options {
        width: 400.0,
        height: 300.0,
        ..Options::default()
    }
}

/// The ids of the tiles, and those of the folder boxes.
fn ids(b: &[u8]) -> (Vec<u32>, Vec<u32>) {
    let (n, m) = (u32_at(b, 4) as usize, u32_at(b, 8) as usize);
    let tiles = (0..n).map(|i| u32_at(b, HEADER_BYTES + i * TILE_BYTES + 32));
    let boxes = HEADER_BYTES + n * TILE_BYTES;
    let folders = (0..m).map(|i| u32_at(b, boxes + i * FOLDER_BYTES + 16));
    (tiles.collect(), folders.collect())
}

#[test]
fn what_is_still_there_has_the_id_it_has_now() -> Res {
    let old = tree(&[
        (2, 1, "games", 0),
        (3, 2, "gone.pak", 5000),
        (4, 2, "stays.pak", 4000),
        (5, 1, "a.bin", 3000),
    ])?;
    let new = tree(&[
        (9, 1, "a.bin", 9000),
        (8, 1, "extra.bin", 2000),
        (7, 1, "games", 0),
        (6, 7, "stays.pak", 1000),
    ])?;
    let games = new.child_named(new.root(), "games").ok_or("no games")?;
    let stays = new.child_named(games, "stays.pak").ok_or("no stays")?;
    let a = new.child_named(new.root(), "a.bin").ok_or("no a")?;

    let bytes = encode_past(&old, &new, new.root(), &opts()).ok_or("not there")?;
    let (tiles, folders) = ids(&bytes);
    assert_eq!(tiles.len(), 3);
    assert_eq!(folders, [new.root().index(), games.index()]);
    assert!(tiles.contains(&stays.index()) && tiles.contains(&a.index()));
    let gone: Vec<_> = tiles.iter().filter(|&&t| t as usize >= new.len()).collect();
    assert_eq!(gone.len(), 1, "an id that nothing has now");

    // Apart from the ids it is the old map: same places, sizes and names.
    let mut plain = encode(&old, &layout(&old, old.root(), &opts()));
    assert_eq!(plain.len(), bytes.len());
    let (n, m) = (tiles.len(), folders.len());
    let at = (0..n)
        .map(|i| HEADER_BYTES + i * TILE_BYTES + 32)
        .chain((0..m).map(|i| HEADER_BYTES + n * TILE_BYTES + i * FOLDER_BYTES + 16));
    for at in at {
        plain[at..at + 4].copy_from_slice(&bytes[at..at + 4]);
    }
    assert!(plain == bytes);

    // A folder further down, and one that was not there then.
    let bytes = encode_past(&old, &new, games, &opts()).ok_or("not there")?;
    assert_eq!(ids(&bytes).1, [games.index()]);
    assert!(encode_past(&new, &old, old.root(), &opts()).is_some());
    let other = tree(&[(2, 1, "a.bin", 3000)])?;
    assert!(encode_past(&other, &new, games, &opts()).is_none());
    Ok(())
}
