//! Tree model, Snapshots and Comparisons. Terms follow GLOSSARY.md.

mod compare;
mod follow;
mod snapshot;
mod store;
mod tree;

pub use compare::{Change, ChangeStatus, Comparison, compare};
pub use follow::Follow;
pub use snapshot::{Snapshot, SnapshotError};
pub use store::{LocalSnapshotStore, Retention, SnapshotInfo};
pub use tree::{
    Children, EntryId, EntryKind, ORPHANS, RawEntry, Remap, SizeKind, Tree, TreeBuilder, TreeError,
    UNKNOWN,
};
