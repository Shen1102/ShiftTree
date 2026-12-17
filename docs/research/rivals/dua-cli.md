# dua-cli (Sebastian Thiel / Byron)

- **Repo:** https://github.com/Byron/dua-cli, shallow clone at `D:\dev\research\dua-cli`, commit `e71d9a0` (2026-12-12). Benchmarked release: v3.1.1. The library is published as `dua-core` 7.0.0 (`crates/dua-lib`).
- **Licence:** MIT, confirmed from `LICENSE`: "Copyright (c) 2019 Sebastian Thiel". The workspace and `dua-core` both say `license = "MIT"`.
- **Attribution if we reuse code:** `Portions copyright (c) 2019 Sebastian Thiel, MIT License (https://github.com/Byron/dua-cli)`, in the adapted file's header and in `THIRD-PARTY-NOTICES`.
- **Stack:** Rust, `crossbeam` deques/channels, `windows-sys`, ratatui TUI, `gix` for the git-aware clean mode, `trash` crate, `inferno` for flame graphs.

## Architecture

- `crates/dua-lib` (`dua-core`): a generic **parallel traversal library**, `walk` / `MultiWalk`. It yields entries in batches, with optional batch visitors, multiple roots on one pool, cancellation and restart (`lib.rs:1-60`). jwalk's README now points here.
- `src/traverse.rs`: builds the in-memory tree for the TUI. `src/aggregate.rs`: the non-interactive `dua aggregate`. `src/snapshot/`: snapshot export and import. `src/diff.rs`: comparing two snapshots. `src/clean.rs`: cleanup discovery. `src/stacks.rs`: folded stacks and flame graphs.

## Scan technique (Walk only; no MFT path)

- **Scheduler:** one root in a crossbeam `Injector`, a LIFO `Worker` per thread plus `Stealer`s. Each successful thief wakes another idle worker, so the pool ramps up only while stealable work remains, and idle workers park (`crates/dua-lib/src/lib.rs:28-45`, pool setup about line 1139). Two orders are available: `ParentFirst` publishes a directory's batch before its children, and `Completion` lets descendants arrive first.
- **Threads:** the default is 0, meaning all logical CPUs, everywhere except macOS, where it is 8 (`src/options.rs:66-69`).
- **Windows listing:** `GetFileInformationByHandleEx(FileIdBothDirectoryInfo)` into a 64 KiB `Vec<u64>` buffer (`crates/dua-lib/src/windows.rs:29, 324-372`).
  - It gives EndOfFile, AllocationSize, LastWriteTime and the 64-bit FileId per entry, with no per-file open.
  - Each directory open makes one `GetFileInformationByHandle` call to get the volume serial (line 333).
  - **Trick:** for a reparse point, `FILE_ID_BOTH_DIR_INFO.EaSize` holds the **reparse tag**, so symlink and junction detection (the name-surrogate bit) costs no extra call (`windows.rs:143-150, 447`).
  - Every offset and length is bounds-checked, and names are copied with `read_unaligned` (`entry_at` 374-460).
- **Verbatim paths:** it builds `\\?\` paths without Win32 name normalisation (`absolute_verbatim_path` 562-640), so trailing dots and spaces and long paths work.
- **Cross-device:** stays on one volume by serial (`src/crossdev.rs`).

## Tree storage and memory per Entry

- `TreeNode` is **48 B**: `size u64, mtime i64 (ns), entry_count u64, name_start u32, name_len u32, parent u32, first_child u32, next_sibling u32, flags u32`. Names sit in one shared byte arena, and rare oversize values go to a side `wide` table. Removed slots are recycled through a free list (`src/traverse.rs:135-160`). That is about 48 B plus the name bytes per Entry, against the README's older "~60 MB per million entries".
- Only one size is kept per node (`u64`), chosen at scan time: apparent or on disk. Toggling means a rescan.
- Hardlinks are tracked in `InodeFilter { HashMap<(u64,u64), u64> }`. **On Windows every file with a FileId is inserted**, because the listing carries no link count (`src/inodefilter.rs:13-35, 79-87`). That is roughly 40–50 B of hash map per file: on a 4M-entry drive the dedupe table rivals the tree itself.

## Size accounting

| Case | dua on Windows |
|---|---|
| Default size | disk usage = `AllocationSize` (`-A` for apparent) (`traverse.rs:2264-2306`) |
| Hardlinks | counted once, the first name met (thread-order dependent); `-l` counts every name |
| ADS | not counted (the listing reports the main stream only) |
| Compressed / sparse | correct through `AllocationSize` |
| Reparse points | name-surrogate tags are links, not followed |
| Cloud placeholders | no special case. Evicted files show their (≈0) allocation, but `RECALL_ON_OPEN` folders **are** listed (the attributes are only exposed under the `unstable` feature, `windows.rs:224-243`) |
| Folder own size | 0 on Windows |

## UI ideas and standout features

- **Snapshots and diff:** `dua aggregate --export scan.dua` writes a streamed, compressed, checksummed snapshot (`DUASNAP\0` v2, with a 32-byte digest) (`src/snapshot/mod.rs:13-20`). Then `dua diff old.dua new.dua` summarises growth (the top 5 by default) (`src/diff.rs`, `options.rs:298-320`). This is the closest rival to our Snapshots + Comparison, though CLI-only and without retention.
- **Git-aware cleanup mode** (`dua clean`): it finds `node_modules` (next to `package.json` / `pnpm-workspace.yaml`), Python caches and venvs, Cargo `target` and Zig caches. **Inside a git repo a candidate must be git-ignored and contain no tracked files**, checked with `gix` (`src/clean/git.rs:40-58`). Folders that contain a `.git` are skipped. Nothing is deleted automatically.
- **Flame graph export** (`dua flamegraph`, `dua stacks`): folded-stacks output that any flame-graph tool reads. It is a cheap "sunburst-like" view.
- **`--ignore-from FILE`** with gitignore syntax, to answer "how much would my backup include?".
- **Multi-stage delete** in the TUI: mark, then review, then confirm. Trash is optional.
- `aggregate --depth N` gives a tree report without the TUI.

## Weaknesses

- No MFT path: every Windows scan is a walk, so it cannot see folders that deny access.
- A hash entry per file on Windows for hardlink dedupe.
- One size per scan, with no instant Logical / Size on Disk toggle.
- No ADS, no explicit Cloud Placeholder handling, and hardlink credit that depends on order.
- TUI only (dark-terminal look); no treemap.

## Code worth reusing or adapting (MIT)

| What | Where | Use in ShiftTree |
|---|---|---|
| Reparse tag via `EaSize` in `FILE_ID_BOTH_DIR_INFO` (no extra call) | `crates/dua-lib/src/windows.rs:143-150, 447` | `scan-walk`: only if we ever switch from `FileIdExtdDirectoryInfo`, which already has `ReparsePointTag` |
| Verbatim `\\?\` path building without normalisation | `crates/dua-lib/src/windows.rs:552-640` | `scan-walk`, safe-delete |
| Work-stealing pool that wakes thieves and parks idle workers | `crates/dua-lib/src/lib.rs:28-60, ~480-520, ~1139` | `scan-walk`, if rayon scope overhead shows in profiles |
| Snapshot framing (magic, version, digest, bounded record length) | `src/snapshot/mod.rs:13-60` | `shifttree-core::snapshot` (we already have zstd files: compare the integrity check) |
| Git-ignored-and-untracked rule for build folders | `src/clean/git.rs:20-60` | `crates/rules` (Risk Level "Safe" only if git-ignored and untracked) |
| Folded-stacks export | `src/stacks.rs` | v1.x CLI export |
