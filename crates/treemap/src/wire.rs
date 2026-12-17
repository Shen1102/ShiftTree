//! The binary layout the page decodes (docs/adr/0005). Little-endian:
//!
//! ```text
//! header   "STM1" · tiles u32 · folders u32 · labels u32
//! tile     x y w h f32 · cushion f32×4 · id u32 · parent u32 · count u32
//!          · group u8 · depth u8 · kind u8 (0 file, 1 smaller items, 2 unknown)
//!          · marks u8 (bit 0: it matches the filter or there is none;
//!                     bit 1: reclaimable space, drawn hatched)
//!          · size f32                                                   (52 bytes)
//! folder   x y w h f32 · id u32 · parent u32                             (24 bytes)
//! label    tile index u32 · length u16 · UTF-8 name
//! ```
//! app/src/lib/treemap.ts reads the same offsets; change both together.

use shifttree_core::Tree;

use crate::layout::{Layout, Tile, TileKind};

pub const HEADER_BYTES: usize = 16;
pub const TILE_BYTES: usize = 52;
pub const FOLDER_BYTES: usize = 24;

/// A tile gets its name drawn when it is at least this big (px).
const LABEL_MIN_W: f32 = 40.0;
const LABEL_MIN_H: f32 = 14.0;

fn labelled(t: &Tile) -> bool {
    t.kind != TileKind::More && t.rect.w >= LABEL_MIN_W && t.rect.h >= LABEL_MIN_H
}

pub fn encode(tree: &Tree, l: &Layout) -> Vec<u8> {
    let labels: Vec<usize> = (0..l.tiles.len())
        .filter(|&i| labelled(&l.tiles[i]))
        .collect();
    let mut b = Vec::with_capacity(
        HEADER_BYTES
            + l.tiles.len() * TILE_BYTES
            + l.folders.len() * FOLDER_BYTES
            + labels.len() * 24,
    );
    b.extend_from_slice(b"STM1");
    for n in [l.tiles.len(), l.folders.len(), labels.len()] {
        b.extend_from_slice(&(n as u32).to_le_bytes());
    }
    for t in &l.tiles {
        for v in [t.rect.x, t.rect.y, t.rect.w, t.rect.h] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for v in t.cushion {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for v in [t.id, t.parent, t.count] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let kind = match t.kind {
            TileKind::File => 0,
            TileKind::More => 1,
            TileKind::Unknown => 2,
        };
        b.extend_from_slice(&[
            t.group,
            t.depth,
            kind,
            u8::from(t.matched) | u8::from(t.reclaimable) << 1,
        ]);
        b.extend_from_slice(&(t.size as f32).to_le_bytes());
    }
    for f in &l.folders {
        for v in [f.rect.x, f.rect.y, f.rect.w, f.rect.h] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&f.id.to_le_bytes());
        b.extend_from_slice(&f.parent.to_le_bytes());
    }
    for i in labels {
        let name = tree
            .entry(l.tiles[i].id)
            .map_or("", |id| tree.name(id))
            .as_bytes();
        // Names are at most 255 UTF-16 units, so this never truncates in practice.
        let name = &name[..name.len().min(u16::MAX as usize)];
        b.extend_from_slice(&(i as u32).to_le_bytes());
        b.extend_from_slice(&(name.len() as u16).to_le_bytes());
        b.extend_from_slice(name);
    }
    b
}
