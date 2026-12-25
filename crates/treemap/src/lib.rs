//! Treemap layout (docs/adr/0005): squarified, nested down to files, with
//! tiles too small to see merged into one "smaller items" tile per folder. The same
//! contents can be laid out as a sunburst instead ([`rings`]).

mod ages;
mod breakdown;
mod groups;
mod layout;
mod rings;
mod squarify;
mod wire;

pub use ages::{AGE_BANDS, AgeBand, Ages, ages};
pub use breakdown::{
    Breakdown, Ext, ExtTotal, Filter, GroupTotal, MAX_EXTS, breakdown, classify, largest,
};
pub use groups::{Group, ext_of, group_of};
pub use layout::{FolderBox, Layout, NO_PARENT, Options, Tile, TileKind, layout, reclaimable};
pub use rings::{ARC_BYTES, Arc, ArcKind, RINGS_HEADER_BYTES, Rings, encode_rings, rings};
pub use squarify::{Rect, squarify};
pub use wire::{FOLDER_BYTES, HEADER_BYTES, TILE_BYTES, encode, encode_past};
