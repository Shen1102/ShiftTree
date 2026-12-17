//! Treemap layout (docs/adr/0005): squarified, nested down to files, with
//! tiles too small to see merged into one "smaller items" tile per folder.

mod breakdown;
mod groups;
mod layout;
mod squarify;
mod wire;

pub use breakdown::{
    Breakdown, Ext, ExtTotal, Filter, GroupTotal, MAX_EXTS, breakdown, classify, largest,
};
pub use groups::{Group, ext_of, group_of};
pub use layout::{FolderBox, Layout, NO_PARENT, Options, Tile, TileKind, layout, reclaimable};
pub use squarify::{Rect, squarify};
pub use wire::{FOLDER_BYTES, HEADER_BYTES, TILE_BYTES, encode};
