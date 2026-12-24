# Snapshots are compressed binary files, not a database

Each Snapshot is one zstd-compressed file holding the flat-array Tree, plus a small index file listing Snapshots. Full-drive Trees are tens of millions of rows, which SQLite writes and reads too slowly for "instant reopen". Snapshots are stored in a configurable data folder defaulting to the fixed drive with most free space (not `%LOCALAPPDATA%`, because the owner's C: is nearly full), with Retention of 10 per Volume / 2 GB total, Pinned Snapshots exempt. Cloud storage of Snapshots was considered and rejected for now; storage sits behind a `SnapshotStore` trait so it can be added.

## Loading damaged files

A Snapshot that loads is always a well-formed Tree: every Entry reachable from the root, no File with children, no folder smaller than its contents (in either size or file count), and Hardlink and exact-name tables pointing inside the Tree. The rest of the app relies on this, for example to add up children's sizes without overflow. Decompression stops past 1,024 times the compressed bytes read (plus 64 MiB), so a "zip bomb" cannot exhaust memory. `crates/shifttree-core/tests/snapshot_fuzz.rs` checks all of this against randomly damaged files.

## Amendment (2026-12-14): where Snapshots are kept

Every Scan is saved as a Snapshot in the background, in ShiftTree's data folder (`%LOCALAPPDATA%\ShiftTree` unless the user chooses another; a one-line `data-folder.txt` there names it). A Snapshot is **not** saved when that would leave less than 10 GB free on the data folder's drive: a tool for freeing space must never be what fills the system drive. The start screen then says so and offers to keep them elsewhere. The data folder is a Forbidden Protected Path, and the user's `rules.toml` lives there too, read again at each Scan.

Opening a saved Scan is instant and makes no full rescan by itself (reading only what changed is another matter, see [ADR 0012](0012-saved-scans-catch-up.md)): a Fast Scan asks for admin rights and reads the whole drive, which should happen only when asked. After a rescan, the Comparison with the last saved Scan of the same place lists the files that changed and what was added or removed whole, biggest first.
