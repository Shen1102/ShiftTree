# eDirStat 2.x (Cody Wyatt Neiman / xangelix), and its MFT crate `ntfs-ng`

- **Repo:** https://github.com/xangelix/edirstat, shallow clone at `D:\dev\research\edirstat`, commit `63f4439` (2026-12-03), version 2.2.0. The prebuilt binaries are sold on itch.io; the source is free.
- **Licence:** MIT, confirmed from `LICENSE`: "Copyright (c) 2026 Cody Neiman". The workspace says `license = "MIT"`.
- **`ntfs-ng` 0.1.0** (https://github.com/xangelix/ntfs-ng, same author), the crate eDirStat uses for every MFT read. It is licensed **`MIT OR Apache-2.0`**, the same dual licence as ShiftTree (ADR 0008), and ships `LICENSE-MIT` and `LICENSE-APACHE`. Read from the cargo registry copy at `D:\dev\.cargo\registry\src\index.crates.io-*\ntfs-ng-0.1.0` (fetched by `cargo build`, not cloned).
- **Attribution:**
  - eDirStat code: `Portions copyright (c) 2026 Cody Neiman, MIT License (https://github.com/xangelix/edirstat)`.
  - `ntfs-ng`, used as a dependency: no header is needed. List it in `THIRD-PARTY-NOTICES`, as `cargo about` or `cargo deny` would.
- **Stack:** Rust 2024, egui/eframe 0.38 (a patched winit fork), `crossbeam` (deque + channels), `mimalloc`, `arc_swap`, `zstd`, `blake3`, `trash`, `sysinfo`. A wasm build is a browser snapshot viewer.

## Architecture

| Crate | Role |
|---|---|
| `edirstat-core` | Arena (`arena.rs`), `.edst` snapshot codec (`snapshot.rs`, `varint.rs`), cleanup rulepack (`cleanup.rs`), Docker domain types, extension stats |
| `edirstat` | Engine: work-stealing traversal (`engine/traversal.rs`), MFT producer (`engine/mft.rs`), batches (`engine/batch.rs`), coordinator (`engine/coordinator.rs`), Docker disk and API collectors. CLI: `--to`, `--benchmark`, `-x` |
| `edirstat-gui` | egui UI: explorer, treemap, deduplicator, cleanup and Docker tabs, and many stats plots |
| `launcher/` | Picks a per-CPU-target build at run time (cargo-multivers style) |

**Data flow:**
1. Producers (traversal workers, or the MFT scan) read a whole folder listing and **reserve one arena slot per entry from a shared atomic counter** (`Slots`). They send the listing as an already linked `ScanBatch`: parent is the folder's slot and `next_sibling` is the next slot (`engine/batch.rs:1-10`).
2. A single coordinator thread copies batches into place, interns names (each batch carries its names once, with hashes) and links each folder to its first child.
3. The coordinator publishes an immutable `FileArenaSnapshot` through `arc_swap` every 100–1000 ms, so the UI never locks the tree (README §2).

## Scan technique

### Walk Scan on Windows (`engine/traversal.rs`)

- Work-stealing on `crossbeam-deque`: an injector plus per-worker deques and stealers, ripgrep-style, with cooperative cancellation every 256 entries.
- **Listing:** `std::fs::read_dir` + `DirEntry::metadata()` (`traversal.rs:433-457`, `edirstat-core/src/arena.rs:1095-1160`).
- **Size:** `node.size = meta.len`, the **Logical Size only**. There is no allocation or Size on Disk field at all (`edirstat-core/src/arena.rs:167`).
- **File ids:** `get_entry_file_id` opens **every folder** a second time by path (`GetFileInformationByHandle`) to get `(volume serial, file index)` for cycle and device checks. Files get `(0,0)`, so **hardlinks are not detected in the walk** (`edirstat-core/src/file_id.rs:20-55`).
- **Cloud:** `RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS` marks the entry `FLAG_DATALESS`, shown with a ☁ badge and excluded from dedupe hashing (`fs_utils.rs:9-16`). The size is still `len`, so a placeholder counts its full logical length.

### Fast Scan (`engine/mft.rs` + `ntfs-ng`)

- It is tried on Windows (and Linux) when the partition is NTFS and the raw volume opens, which needs admin. A raw `$MFT` dump file can also be scanned offline (`fs_utils::find_mft_file`).
- **ntfs-ng's scan engine** (`DESIGN.md` "The scan"):
  - `$MFT` is cut into 4 MiB chunks, and worker threads claim chunks from an atomic counter. Each thread has its own aligned buffer.
  - On Windows a **pool of handles** is used, because a synchronous handle serialises reads.
  - A failed read is retried record by record, so a bad sector loses only its own records.
  - Each slot is classified as a record (fixup applied in place and reversible, number checked against its place), zeros, damage, unreadable or unmapped.
  - A caller-chosen **Projection** is monomorphised, so a five-field disk-usage pass never touches the rest of a record.
  - Results are delivered in record order through a reorder buffer with a bounded window, or as they finish.
  - It uses no global locks and no per-record allocation, and has **no dependencies**. Threads come from `std::thread::scope`.
- eDirStat caps the MFT scan at **8 threads**. Its comment: "8 threads 15% faster than 32 on a 16-core machine, with a third of the CPU time" (`engine/mft.rs:36-38`). It does **not** pass `$MFT:$BITMAP` to `Scan::in_use`, which ntfs-ng supports (`scan.rs:223-228`), so free records are read too.
- **`Usage` projection** (`ntfs-ng/src/usage.rs:57-75`): one **48-byte entry per live name** (record, parent ref + sequence, size, allocated, created, modified, name offset/len, flags), with names in each chunk's arena. Only base records that have an `$ATTRIBUTE_LIST` are remembered for the extension-record fold. DOS aliases are dropped as they are read. The crate's note: "a third of what the file table does" on a 1.85M-record volume.
- **Paths** (`ntfs-ng/src/index.rs`, `DESIGN.md` "Paths"): a `DirectoryIndex` keeps 4 B per record plus the directories, and resolves every folder's chain to the root once, iteratively. It detects cycles and depth limits and classifies broken chains as `Orphaned`, `Detached`, `Cycle`, `TooDeep` or `Unnamed`. A **`PathPolicy`** says which links count: `LIVE`, `STRICT` (root must be record 5, in use, a directory named `.` that is its own parent), or `RECOVERY` (deleted parents allowed).
- **eDirStat's tree build** (`engine/mft.rs:46-260`): `usage.parents(threads)` → `group()` gives children per folder as offsets + members. It follows the scanned folder's path components case-insensitively from the root, **so a folder scan can be served from the MFT**. Then it streams `ScanBatch`es depth-first to the coordinator, with a visited bitset against loops.
- **Stale sizes:** when `entry.size_untrusted()` (no unnamed `$DATA` was found, so the size came from `$FILE_NAME`, often stale), eDirStat **asks the file system** (`symlink_metadata`) for the real size (`engine/mft.rs:155-177`).

## Tree storage and memory per Entry

- `FileNode` is **40 B**, `#[repr(C, align(8))]` and `bytemuck::Pod`. It holds `name_id u32, parent u32, first_child u32, next_sibling u32, size u64, modified u32, created u32, file_count u32, flags u8 + 3 pad` (`edirstat-core/src/arena.rs:14-46`). Names go in a deduplicated `StringPool`. In practice that is about 40 B plus amortised name bytes per Entry.
- `.edst` v3 snapshots: a 72-byte header, then DFS pre-order **columnar** data (control bytes, LEB128 varint columns for name ids and sizes, zigzag timestamp deltas, varint counts), then a varint-framed string pool, optionally zstd-wrapped (`.edst.zst`). They decode "in milliseconds" and can be opened in the browser (wasm) (`snapshot.rs`, README §4).

## Size accounting

| Case | eDirStat Walk (Windows) | eDirStat Fast Scan (via ntfs-ng `Usage`) |
|---|---|---|
| Size shown | Logical Size (`len`) only | `entry.size` = Logical Size (the allocated value is read but not kept in `FileNode`) |
| Size on Disk | not available | not shown, although ntfs-ng provides `allocated` (with total-allocated for compressed/sparse) |
| Hardlinks | not detected: every name is counted | `Usage` has one entry per name with the file's values copied in, so **each name counts in full** |
| ADS | not counted | not counted (unnamed `$DATA` only, `usage.rs:324-350`) |
| Resident data | n/a | `allocated = size` for resident `$DATA` (`usage.rs:328-333`). disktree counts 0 |
| Cloud placeholders | full logical length, ☁ flag | REPARSE_POINT flag; size as stored |
| Reparse points | `is_symlink` from std; not followed | `LINK` only for SYMLINK and MOUNT_POINT tags (`usage.rs:236-238`) |

eDirStat is therefore **not a Size on Disk tool on Windows**. Its "up to 2.5×" speed claim compares a logical-size scan with allocated-size scans.

## UI and visualisation ideas

- **Plots:** file-size distribution, age vs size scatter, directory composition, size by extension (box plot), linked temporal timelines, and duplicate waste by extension (`edirstat-gui/src/stats/*.rs`). The cheapest high-value ones for us are the age-vs-size scatter and duplicate waste by extension.
- **7-stage duplicate finder** (`edirstat-gui/src/stats/deduplicator.rs`): size partition → first 4 KiB → middle 4 KiB → last 4 KiB → a block every 100 MB → full BLAKE3 → re-check timestamp and `is_file` just before acting. It is hardlink-aware and skips dataless and special files. Its helpers select duplicates "keep oldest / newest / shortest path", then trash, delete or **replace with a hardlink**.
- **Cleanup rulepack** (`edirstat-core/src/cleanup.rs:12-60`):
  - Fingerprint rules match a folder shape anywhere; path rules match well-known locations.
  - Two tiers: **Regenerable** (may be deleted) and **ToolMediated**, which is display-only and carries the tool's own cleanup command (e.g. `docker system prune`).
  - Ranking: `score = size × staleness × tier_weight`. Staleness grows linearly with age up to a cap at 270 days, and findings under 1 MiB are dropped.
- **Docker tab:** Docker Desktop's VM disk image shows its **real allocated** size, not its full logical size (the `unsafe` feature, Windows). Container and image space is collected disk-first, without the daemon.
- Badges: ☁ cloud, 🔗 link, ⚙ special, 🔒 no permission. Regex filter, 20 languages, High Contrast theme.

## Standout features

- An MFT parser built as a **separate, hardened, fuzzed, zero-dependency, dual-licensed crate**, with `tests/live_windows.rs` comparing every name, size, flag and stream with what Windows reports on real volumes. Those volumes have compressed, sparse, uninitialised, fragmented and alternate streams, 300 hardlinks to one file, reparse points, deleted files, a path longer than `MAX_PATH`, and a shadow copy (`DESIGN.md` "Testing").
- MFT for folder scans, and offline `$MFT` dump scanning.
- Lock-free snapshot publishing to the UI.
- Snapshots viewable in a browser.

## Weaknesses

- No Size on Disk, no hardlink dedupe and no ADS on Windows: totals overstate what deleting would free.
- The walk uses `std::fs::read_dir` plus a second open per folder for its id: slower than `FileIdExtdDirectoryInfo` (see the benchmark).
- A single coordinator thread serialises all tree building. At 40 B/entry with `u32` timestamps (2106 limit), creation times are kept but logical/on-disk cannot both be.
- Prebuilt binaries are paid. That is a friction point we can beat with free Releases.

## Code worth reusing or adapting

| What | Where | Use in ShiftTree |
|---|---|---|
| **Depend on `ntfs-ng` directly** for record, attribute, runs, USA, boot and `$ATTRIBUTE_LIST` parsing, the scan engine and the directory index (MIT OR Apache-2.0, `forbid(unsafe_code)`, no deps, fuzzed) | crate `ntfs-ng 0.1.0`: `src/scan.rs`, `src/usage.rs`, `src/index.rs`, `src/volume.rs`, `src/record.rs`, `src/usa.rs` | `scan-ntfs`. Write our own Projection that keeps allocated, **sums named `$DATA` allocations (ADS)**, counts resident as 0 and records link counts. See adopt-permissive.md |
| Live-volume test fixtures script idea (compressed, sparse, ADS, 300 hardlinks, long path, shadow copy) | `ntfs-ng` `scripts/windows-live-fixtures.ps1`, `tests/live_windows.rs` (in the ntfs-ng repo, not in the crate package) | `scan-ntfs` integration tests, Fast Scan = Walk Scan parity |
| Slot reservation from a shared counter, so listings arrive pre-linked | `crates/edirstat/src/engine/batch.rs` | `scan-walk` → `TreeBuilder` (avoids the HashMap key→id) |
| MFT-for-folder: follow path components from the root case-insensitively | `crates/edirstat/src/engine/mft.rs:93-113` | `scan-ntfs` (an opt-in "scan folders from the MFT") |
| Re-ask the file system for sizes when `$DATA` was absent (`size_untrusted`) | `crates/edirstat/src/engine/mft.rs:155-177` | `scan-ntfs` |
| 7-stage duplicate pipeline | `crates/edirstat-gui/src/stats/deduplicator.rs` | v1.x duplicate finder (ROADMAP) |
| Cleanup tiers + staleness score + ToolMediated command | `crates/edirstat-core/src/cleanup.rs:12-120, ~480-490` | `crates/rules` |
| Columnar varint snapshot layout | `crates/edirstat-core/src/snapshot.rs`, `varint.rs` | `shifttree-core::snapshot` (compare its size with ours) |
