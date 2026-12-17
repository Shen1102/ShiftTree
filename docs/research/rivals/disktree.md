# disktree (Tobi Lütke)

- **Repo:** https://github.com/tobi/disktree, shallow clone at `D:\dev\research\disktree`, commit `8bc10da` (2026-12-12), workspace version 1.6.0.
- **Licence:** MIT, confirmed from `LICENSE`: "Copyright (c) 2026 Tobi Lütke". Workspace `Cargo.toml` says `license = "MIT"`.
- **Attribution if we reuse code:** keep the MIT notice. Put `Portions copyright (c) 2026 Tobi Lütke, MIT License (https://github.com/tobi/disktree)` in the file header of any adapted file and in `THIRD-PARTY-NOTICES`. MIT is compatible with our MIT OR Apache-2.0 (ADR 0008).
- **Language and stack:** Rust 2024 edition (MSRV 1.97), rayon, `windows-sys`, GPUI through `gpui-omarchy` for the desktop app, ratatui for `disktree-cli`, `redb` + Protobuf for its scan cache. The workspace denies `unsafe_code` except in `windows.rs` and pedantic clippy is an error.

## Architecture

| Crate | Role |
|---|---|
| `disktree-scanner` | Every scan backend (Linux `statx`/io_uring, macOS `getattrlistbulk`, Windows `FileIdExtdDirectoryInfo` + `$MFT`). It also owns the compact `TreeArena`, the persistent cache DB (`db.rs`, redb), a stale-while-revalidate `ScanSession` (`session.rs`) and a bounded-memory streaming walker (`stream.rs`) |
| `disktree-core` | No UI. Classification (`classify.rs`), "worth a look" (`insights.rs`), squarified layout (`treemap.rs`), free-space accounting (`space.rs`), safe removal (`removal.rs`), SSH remote protocol (`remote.rs`), agent-prompt export (`export.rs`) |
| `disktree-app` | GPUI desktop treemap app (`state.rs`, 6.5k lines; `views.rs`) |
| `disktree-cli` | TUI plus `--json` / `--ndjson` output. This is the non-interactive mode we benchmark |

The app runs the scanner in-process. Elevation is a "Restart as Administrator" relaunch of the whole app (`windows.rs:647 run_elevated`). That differs from our ADR 0003 (separate elevated Scanner).

## Scan technique: Fast Scan ($MFT), `crates/disktree-scanner/src/mft.rs`

Used only for a whole NTFS drive, only when elevated and only without `--follow-links`. Any failure returns `None` and the walk runs instead (`mft.rs:17-20`, `scan` at 168-244).

1. **Volume open** `\\.\C:` with `FILE_FLAG_NO_BUFFERING`, so the table bypasses the file cache (`open_volume` 263-271). Reads are 4 KiB-aligned into an aligned buffer (`read_at` 690-701).
2. **Boot sector** parsed with every size checked: sector 512..4096, cluster up to 2 MiB, record 1024..4096 (`geometry_of` 292-332).
3. **$MFT layout.** It reads record 0, follows its `$ATTRIBUTE_LIST` when the MFT has outgrown one record (capped at 4096 list records), and collects `$DATA` runs plus `$MFT:$BITMAP`. It sanity-checks that the runs are no larger than the volume and that the last cluster is readable (`table_layout` 334-406, `decode_runs` 560-587).
4. **Read planning from `$BITMAP`.** It reads only used records and spans free gaps under 1 MiB (`GAP_BYTES`). Reads are at most 16 MiB (`CHUNK_BYTES`) and cluster-aligned (`plan_reads` 509-558). The constant comments record measurements: through BitLocker, 16 threads at 1 MiB moved 2 GB/s and at 16 MiB 4.2 GB/s. With a 1 MiB gap a 4M-record C: took 3.44 s, against 3.60 s with a 4 MiB gap (`mft.rs:41-55`).
5. **Parallel read + parse.** One list of reads per rayon thread, read `i` going to list `i % threads`, so all threads sweep the disk together. Each thread has its own non-overlapped volume handle and buffer. Records are decoded straight into a pre-sized `Vec<Info>` slot per record while other reads are still in flight (`read_records` 613-688).
6. **Record decode** (`parse_record` 754-873):
   - It checks the `FILE` signature and applies the **update-sequence fixup with sequence verification**: a torn record is rejected (`fixup` 916-939).
   - It reads `IN_USE` / `IS_DIRECTORY` flags and the sequence number.
   - `$STANDARD_INFORMATION`: mtime and attributes. `$FILE_NAME`: parent reference + sequence. DOS (8.3) names are dropped, and so are names that are empty, `.`, `..` or contain `\ / NUL` (`file_name` 887-913).
   - `$DATA`: allocated bytes are summed over **every** stream, named ADS included. Only the unnamed stream's first piece gives the length. For compressed/sparse streams it uses the total-allocated field at 0x40 instead of 0x28 (`Attribute::sizes` 966-979). Resident data counts 0 allocated.
   - `$REPARSE_POINT` tag, with the `$FILE_NAME` reparse tag as fallback.
   - Extension records (base ref ≠ 0) are kept aside and merged into their base only when the base's sequence matches. Stale extension records left behind by a reused base are therefore dropped (`merge` 1006-1066).
7. **Names.** Each chunk keeps one `String` of names. An `Entry` is `{parent u32, parent_seq u16, child u32, chunk u32, at u32, len u16}`, about 20 B, with no per-name allocation. The entries are `par_sort`ed by parent, and a prefix-sum `starts[]` gives each directory's children (`starts` 273-284).
8. **Tree build.** It runs an iterative DFS from record 5 and checks `parent_sequence == parent.sequence`, so a name pointing at a reused folder is skipped. Records < 16 are skipped, and so are self-parents. It has a depth cap (1024) and a counter that refuses to build more directories than names exist, which guards against crafted loops. Links (`NAME_SURROGATE` reparse) become symlink leaves. **Evicted cloud directories are not entered** (`build_arena` 1106-1211).
9. **Free the scratch tables on a background thread**, so the caller does not wait for hundreds of MB to be freed (`mft.rs:232-236`).

Claimed result (README "On Windows"): 4M-file C: in about 3.4 s elevated, walk about 20 s. We could not reproduce elevated runs (non-elevated only, by rule).

**What it does not do:** no orphan folder (unreachable records are just dropped), no `$INDEX_ALLOCATION` / directory own size (directories cost 0), no USN journal, and no NTFS reserved-space display. Hardlink credit goes to the first name met in DFS order, not the alphabetically first.

## Scan technique: Walk Scan, `crates/disktree-scanner/src/walk.rs` + `windows.rs`

- **Listing:** `GetFileInformationByHandleEx(FileIdExtdDirectoryInfo)` with a 64 KiB buffer gives EndOfFile, AllocationSize, LastWriteTime, attributes, reparse tag and the 128-bit FileId per entry, with no per-file open. It falls back to `std::fs::read_dir` when the file system rejects the class (`read_dir` 223-256, `record` 337-416). This is the same approach as our `scan-walk/src/win.rs`.
- **Name decode** goes straight to `Box<str>` in one pass. Only names with unpaired surrogates also keep the exact `OsStr` (`decode_name` 418-441), so a non-UTF-16-clean name still opens.
- **FileId validity:** the high 64 bits must be 0 (true on NTFS) and the id must be non-zero, since FAT and exFAT ids are not unique. On ReFS the ids use both halves, so hardlinks there are counted per name (an overcount) (`file_id` 443-450).
- **Parallelism:** one `rayon::scope` per root, with a "+1 completion sentinel" per directory so a directory finishes only after its own listing and every child task (dust's design). A lock-free `SkipOracle` skips subtrees that are fresh in the cache, and a `PauseGate` lets a user-focused subtree pre-empt a background refresh (`walk.rs:1-16`).
- **Hardlinks on Windows walk:** every file carries `(volume serial, file id)` as its identity (`walk.rs` `leaf_facts`, Windows impl). Deduplication happens at `aggregate` with an `FxHashSet` over every identity: the first one seen keeps its size (`tree.rs:2585-2610`). This costs a `HardlinkEntry` for **every** file on Windows, because the directory listing carries no link count.
- **Mount points / junctions** are not entered, so a scan stays on one volume. `-l` follows them.
- **Cloud:** `RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS` directories are not opened, so the scan never hydrates them.

## Tree storage and memory per Entry (`tree.rs`, `leaves.rs`, `names.rs`, `compact.rs`)

- Only **directories** get fixed slots: `DirSlot`, 36 B (`tree.rs:228-245`). It holds name ref, parent, first child, compact allocated and apparent sizes, packed files/dirs counts, compact mtime, leaf block location and packed meta. Rare large values overflow into side hash maps.
- **Leaves**, about 85% of entries, are packed per directory into variable-width delta-varint blocks inside 4 MiB `ChunkedBytes` chunks, which never grow by doubling copies. The claim is **5–16 B per leaf** against about 90 B for a naive node (`leaves.rs:1-10`).
- **Names:** a Bloom filter admits a name to the dictionary only on its **second** occurrence. Singletons stay inline, and repeats become a 2- or 3-byte id. The Bloom filter and hash are dropped when the build ends (`names.rs:1-14`).
- CHANGELOG 1.6.0: "8–12× lower peak RAM".
- Trade-off: leaves are not randomly addressable by a stable index. A node is `(dir, leaf-ordinal)` and leaf blocks are immutable. Toggling hidden or apparent size re-aggregates instead of mutating.

## Size accounting

| Case | disktree (Fast Scan) | disktree (Walk Scan) |
|---|---|---|
| Size on Disk | sum of allocated over all `$DATA` streams | `AllocationSize` from the listing (unnamed stream only) |
| ADS | counted in allocated | **not counted** (the listing reports only the main stream) |
| Compressed / sparse | total-allocated field (0x40) | `AllocationSize` (already the real allocation) |
| Resident (in-record) | 0 | 0 (NTFS reports 0) |
| Hardlinks | counted once; first in DFS order keeps size | counted once; first identity seen keeps size |
| Reparse points | name-surrogate tags become link leaves, not followed | same |
| Cloud placeholders | evicted dirs skipped; evicted files use their real allocation (≈0) | same |
| Folder own size | 0 | 0 |

The two paths therefore **disagree on ADS**, which is exactly what our ADR 0004 "totals must match" test is meant to catch.

## UI and visualisation ideas

- **Colour by kind of data** (code, agent scratch, toolchains, synced, git, media, documents, caches), with a **diagonal hatch for reclaimable space**, independent of colour. Kinds come from directory names plus sibling checks: `target` only next to `Cargo.toml`, `node_modules` only next to `package.json`. An unknown top-level folder takes the kind of its largest recognisable child (`classify.rs:186-295`). Windows-specific names include Temp, CrashDumps, INetCache, D3DSCache, DXCache, npm-cache and `$Recycle.Bin` (`classify.rs:675-700` tests).
- **"Worth a look" panel:** the largest non-nested candidates (reclaimable, agent worktrees, experiments untouched for a month) (`insights.rs:43-56`).
- **Free-space meter with a projection:** "free now / free after the marks". It counts only marks on the same volume. After removal it measures the **real** change in free space (`space.rs`).
- **Mark, then review, then commit.** Marking a folder absorbs marks inside it and the saving is never double-counted. Trash is the default; a permanent delete always asks.
- **Scroll-to-zoom-then-enter** as one continuous gesture, back/forward history, sibling dropdown on breadcrumbs, and an editable path bar (`ctrl l`).
- **Live top-level preview during a walk:** at most 1 update/s and at most 128 named buckets plus overflow. It cannot be navigated or acted on, and it is replaced by the real tree.
- **Widening reuse:** going from `~` to `/` hands the already-measured subtree to the wider walk, so only what lies outside is read.
- **Export the marked list as a prompt for a coding agent.** Control characters and newlines in names are escaped (`export.rs`).
- **Git status of a selected checkout** (changes, stashes, unpushed commits) before you delete it (`disktree-app/src/git.rs`).

## Standout features

- A persistent scan cache (redb) with stale-while-revalidate. The CLI default is "fresh for 15 minutes", with `--refresh`, `--stale` and `invalidate PATH`.
- Read-only SSH remote scanning with an uploaded static helper, checksummed and content-addressed. The remote side only exports a delete script that checks the machine identity first.
- A refused-path list for Windows: Windows, Program Files, ProgramData, System Volume Information, `$Recycle.Bin`, Recovery, Boot, bootmgr, pagefile/hiberfil, any folder holding a profile, and every `C:\Users\*` (`removal.rs:300-345`).
- It flushes the volume after its own deletions so an MFT rescan sees them.

## Weaknesses

- The Fast Scan works on whole drives only, and the elevated path relaunches the **whole GUI** elevated, with the same elevated-WebView risk that ADR 0003 avoids. It has no folder-from-MFT option.
- The Windows walk keeps an identity for every file to dedupe hardlinks: memory per file, plus a hash set at aggregate time.
- ADS count in the Fast Scan but not in the walk, so totals differ between modes.
- Hardlink credit depends on traversal order, so it is not deterministic across runs in the walk (rayon order).
- No orphan accounting: records whose parent chain is broken silently disappear from the totals.
- No snapshot history or comparison over time. The cache is for speed, not history.
- Linux/Omarchy first. GPUI on Windows is newer, and the Windows MFT tree is not streamed into the live preview ("The Windows file-table fast path still waits for its complete tree").

## Code worth reusing or adapting (MIT, attribution above)

| What | Where | Use in ShiftTree |
|---|---|---|
| Boot-sector geometry with bounds | `crates/disktree-scanner/src/mft.rs:286-332` | `scan-ntfs` |
| $MFT run list + $ATTRIBUTE_LIST + $BITMAP, with sanity caps | `mft.rs:334-406, 445-476, 560-587` | `scan-ntfs` |
| Bitmap-driven read planning (gap 1 MiB, chunk 16 MiB, cluster-aligned) | `mft.rs:41-55, 509-558` | `scan-ntfs` (benchmark the constants on D: and C:) |
| Per-thread handle + round-robin read lists, parse into pre-sized slots | `mft.rs:613-688` | `scan-ntfs` |
| Fixup with check-value verification | `mft.rs:916-939` | `scan-ntfs` (fuzz target) |
| Attribute iterator and compressed/sparse allocated field | `mft.rs:941-1004` | `scan-ntfs` |
| Extension-record merge with sequence check | `mft.rs:1006-1066` | `scan-ntfs` |
| Parent-sorted name table with prefix-sum `starts` | `mft.rs:273-284, 1070-1104` | `scan-ntfs` → `shifttree-core::TreeBuilder` |
| Synthetic-record test helpers (`resident`, `non_resident`, `record`) | `mft.rs:1244-1320` | test fixtures for `scan-ntfs` |
| Lossy name decode that keeps the exact name | `windows.rs:418-441` | `scan-walk` |
| FileId validity rule (high half 0, non-zero; ReFS caveat) | `windows.rs:443-450` | `scan-walk` |
| Leaf-packing and Bloom name dictionary *ideas* | `leaves.rs`, `names.rs` | `shifttree-core` Tree / Snapshot format (re-implement, the design is what matters) |
| Windows protected-paths list | `disktree-core/src/removal.rs:300-345` | ShiftTree safe-delete |
| Windows cache names for Cleanup Rules | `disktree-core/src/classify.rs:186-295` | `crates/rules` |
