# Feature adoption plan

What ShiftTree takes from its rivals, merged from:

- [rivals/adopt-permissive.md](rivals/adopt-permissive.md): disktree, eDirStat, dua-cli, gdu (all MIT; code may be reused with attribution)
- [rivals/adopt-copyleft.md](rivals/adopt-copyleft.md): WinDirStat, SquirrelDisk, QDirStat (GPL/AGPL; **ideas only**, implemented independently, see ADR 0001)
- [rivals/benchmark.md](rivals/benchmark.md): measured on D: (4.02M Entries, warm, non-elevated)

Terms follow [GLOSSARY.md](../../GLOSSARY.md). Effort: S ≈ a day, M ≈ days, L ≈ a week+. "P/C" = source is Permissive or Copyleft.

## Where we stand (benchmark, D:, warm, median of 3)

| Tool | Time | Peak memory | Size on Disk |
|---|---|---|---|
| dua 3.1.1 | **5.8 s** | 216 MB | 727.16 GiB |
| eDirStat 2.2.0 | 7.7 s | ~650 MB | Logical only |
| gdu 6.0.0 | 8.6 s | ~50 MB (top-level only) | Logical only |
| disktree-cli 1.6.0 | 9.7 s | 237 MB | 727.16 GiB |
| **ShiftTree Walk Scan** | 12.2 s | **1,092 MB** | 727.12 GiB |

ShiftTree's Walk Scan is 2× slower than dua and uses ~5× the memory of tools that also keep a full Tree. Fast Scan (elevated) was not measured for anyone.

## Phase 0 — fix now (before the Scanner process)

| # | Item | From | Effort | Touches |
|---|---|---|---|---|
| 0.1 | **Long paths:** open folders via `\\?\` verbatim paths. Today 12 deep `node_modules` folders on D: (~40 MB) fail and are left out | dua (P) | S | `scan-walk` |
| 0.2 | **Lower-memory TreeBuilder:** pre-linked batches with per-batch name arenas instead of a `String` per RawEntry plus two big hash maps; group Hardlinks by sorting `(file id, entry)` pairs instead of a `HashMap<u64, Vec<u32>>`. Target < 300 MB for 4M Entries and dua-class speed | eDirStat, disktree (P) | M | `shifttree-core`, `scan-walk` |
| 0.3 | **FileId validity:** trust only non-zero ids with zero high bits on NTFS; never merge Hardlinks on FAT/exFAT; keep the full 128-bit id on ReFS | disktree (P) | S | `scan-walk` |
| 0.4 | **WOF-compressed files** (CompactOS, `compact /exe`): Walk Scan reads the compressed size so `C:\Windows` and Program Files are right | WinDirStat (C) | S | `scan-walk`, ADR 0007 |
| 0.5 | **Seek-penalty-aware thread count:** few threads on HDDs, many on SSD/NVMe, capped on network shares | WinDirStat (C), gdu (P) | S | `scan-walk` |
| 0.6 | **Exact UTF-16 names** kept when not valid Unicode, so open/reveal/delete work on odd names | disktree (P) | S | `scan-walk`, `shifttree-core` |

## Phase 1 — Scanner process and Fast Scan (roadmap steps 2 and 5)

| # | Item | From | Effort | Touches |
|---|---|---|---|---|
| 1.1 | **Build Fast Scan on `ntfs-ng`** (MIT OR Apache-2.0, fuzzed, live-tested, no deps) with our own size Projection, instead of writing a parser from scratch. disktree's `mft.rs` (MIT) is the fallback | eDirStat (P) | M | `scan-ntfs`, ADR 0004 |
| 1.2 | **Projection rules:** WOF stream as the real allocation; resident data = 0 on disk; keep per-record name counts (Hardlinks for free); keep recall attributes for Cloud Placeholders; ADS per decision D2 | disktree (P), WinDirStat (C) | S–M | `scan-ntfs`, ADR 0007 |
| 1.3 | **Read only in-use records** (from `$MFT:$BITMAP`), large aligned unbuffered reads; **parallel on SSD, disk order on HDD**; ~8 threads max | disktree (P), WinDirStat (C) | S | `scan-ntfs` |
| 1.4 | **Reject torn records** (update-sequence check) and mark the folder as partial instead of failing | WinDirStat (C), ntfs-ng | S | `scan-ntfs` |
| 1.5 | **Parity fixtures on a scripted VHDX:** compressed, WOF, sparse, ADS, 300 hardlinks, junction, symlink, long path, cloud placeholder, folder Scan containing only a non-first Hardlink | ntfs-ng (P), WinDirStat (C) | M | `scan-ntfs`, `scan-walk` |
| 1.6 | ✅ **Live top-level preview** while scanning (≤ 1 update/s, ≤ 128 buckets + "other") | disktree (P) | S–M | Scanner protocol, app |
| 1.7 | ✅ **Incomplete-scan markers:** partial flag propagated to ancestors, badge in list and treemap, "Unreadable folders" list with reasons, CLI exits non-zero | WinDirStat, QDirStat (C) | S | `shifttree-core`, scanners, app |
| 1.8 | ✅ (`<Free space>` as a header figure; a treemap tile waits for Phase 2) **`<Unknown>` and `<Free space>` Entries** at the Volume root so totals reconcile with Explorer (reserved/metadata, inside unreadable folders, remainder) | WinDirStat, SquirrelDisk (C) | S | `shifttree-core`, Scanner, app |

## Phase 2 — Treemap (roadmap step 4)

| # | Item | From | Effort |
|---|---|---|---|
| 2.1 | ✅ **Visible "N smaller items" tile** for culled Entries — display aggregation only, never drop at scan time | SquirrelDisk, WinDirStat, QDirStat (C) | S |
| 2.2 | ✅ for zoom and the size switch (deletes and rescans wait for Phase 3) **Keyed morph animation** for zoom, deletes and rescans | SquirrelDisk, WinDirStat (C) | M |
| 2.3 | ✅ **Hover highlights the parent folder** and dims the rest; full path tooltip | QDirStat, WinDirStat (C) | S |
| 2.4 | ✅ (diagonal stripes over Safe and Caution Suggestions, light on dark tiles and dark on light; "Hatch reclaimable space" in the ⋯ menu) **Hatched tiles for reclaimable space**, independent of colour | disktree (P) | S |
| 2.5 | ✅ (plus a colour-blind-safe palette: Tol "muted" + Okabe–Ito orange, checked by simulation) **Cushion presets** (Classic, Flat, Soft, High contrast), brightness-normalised palette | WinDirStat (C); published method | S |
| 2.6 | ✅ (follows the zoom root, not the selection) **File-type breakdown follows the zoom root/selection**; click a type to filter | WinDirStat, QDirStat (C) | S |

## Phase 3 — Snapshots, cleanup and safe delete (roadmap steps 6–7)

| # | Item | From | Effort |
|---|---|---|---|
| 3.1 | ✅ (saved after every Scan, opened at once from the start screen, Comparison listed after a rescan; the Comparison is animated in the treemap on a click; an opened Snapshot is brought up to date from the change journal, never by a full rescan; see ADR 0006 and 0012) **Open the last Snapshot instantly, rescan in the background, animate the Comparison** | disktree (P) | S–M |
| 3.2 | ✅ (seeded mutation fuzzing in stable Rust tests, not cargo-fuzz; 2M-case run clean) **Fuzz the Snapshot loader** like the MFT parser | QDirStat crash history (C) | S |
| 3.3 | ✅ (format, matching and six starter rules in `crates/rules`, see docs/cleanup-rules.md; the git check is a Caution for now) **Cleanup Rule schema:** `markers` (e.g. `target` + `Cargo.toml`, `CACHEDIR.TAG`), `under`, and a **tool-mediated** Risk Level that shows the owning tool's command; build folders in git repos are Safe only if git-ignored and untracked | gdu, eDirStat, dua (P); QDirStat (C) | S–M |
| 3.4 | ✅ (both scans now keep modified times, a folder having its newest; within a rule items rank by size × (¼ + ¾ × age up to 90 days); items under 1 MiB are counted but not listed) **Rank Suggestions by size × staleness**, drop under 1 MiB | eDirStat (P) | S |
| 3.5 | ✅ (37 built-in rules, each with an example and a near miss; Windows' own areas point to Disk Cleanup, DISM or powercfg) **Curated Windows junk list** (Temp, CrashDumps, INetCache, D3DSCache, npm/pnpm caches, `.next`, …) | disktree (P) | S |
| 3.6 | ✅ (decision logic and lookups in `crates/rules`; not yet wired to a delete) **Protected paths with three verdicts** (Forbidden tree / Forbidden exact / Caution), the **ancestor rule**, resolved from known-folder APIs (not hard-coded `C:`), Volume roots and ShiftTree's own folders included | SquirrelDisk (C), disktree (P) | S–M |
| 3.7 | ✅ (no modified times in Scans yet, so: still there, same kind, not now a link, not Forbidden on disk, not grown by >25% and >100 MB; see ADR 0009) **Re-verify every Entry right before deleting** (same size + modified time or file id); skip and report changed ones | SquirrelDisk, WinDirStat (C) | S |
| 3.8 | ✅ (the Cleanup tab's footer shows the drive's free space now → once the Recycle Bin is emptied, live as items are ticked; the result shows it measured before and after plus the Recycle Bin's size) **"Free now / free after deleting" meter**, then the measured change | disktree (P) | S |
| 3.9 | ✅ (the app asks the shell for no icons, thumbnails or previews at all, and Safe Delete skips anything that is or holds a Cloud Placeholder, since recycling it deletes the cloud copy too) **Never ask the shell about Cloud Placeholders** (icons, thumbnails, previews) so browsing never downloads | WinDirStat bug (C) | S |

## v1.x

- ◐ (Duplicates tab: size buckets → BLAKE3 fingerprint of 3×64 KiB, one reader thread per processor (up to 16), fingerprints remembered in the data folder and reused while a file's size and modified time are unchanged, Probable/Same labels, "Check every byte" per group, Hardlinks and Cloud Placeholders left out, biggest savings first, minimum size 1/10/100 MB; deleting ticked copies through the Review screen, with keep rules (outside Downloads, oldest, newest, shortest path) that never tick what a project or program may need; still to do: replace-with-hardlink) **Duplicate finder:** size buckets while scanning → quick fingerprint (head/tail) → exact BLAKE3 for anything acted on ("probable" label otherwise); Hardlinks never duplicates; skip Cloud Placeholders; biggest savings first; fingerprint cache; keep rules; re-verify; optional replace-with-hardlink (SquirrelDisk, WinDirStat (C); eDirStat (P)).
- **Hilbert/Moore layouts for Comparisons** — stable between Snapshots; take from the MIT HPI prototype.
- ✅ (version 7, 36% smaller at the same speed; ADR 0006) **Compact Snapshot encoding** (delta-varint leaf blocks, interned names) before the format is frozen (disktree, eDirStat (P)).
- ◐ (`shifttree-cli` scans, lists, exports CSV/JSON, and compares: `shifttree-cli b.snap --since a.snap`) **CLI:** `shifttree diff a.snap b.snap`, flame-graph export, `--ignore-from`, age filters; answer from the running app when possible.
- ◐ (sunburst; the Age tab: space by when files were last changed, a click filters the map and list) **Views:** icicle/flame graph, sunburst with folded tails, age and size-distribution charts, age × size scatter.
- **Folder scan via the MFT**; live updates on non-USN Volumes via change notifications.
- ✅ (Cleanup tab, Caution, never ticked in bulk: docs/cleanup-rules.md) **Leftovers of uninstalled apps**; still open: Docker VHDX + `docker system prune` Suggestion, copy-before-delete, user-defined actions (opt-in), hand-off of marked list to a coding agent.
- **Not adopting:** deleted-file recovery, secure erase, sponsor banners, permissions view, cloud-bucket scanning, scan-time pruning.

## Decisions needed

| # | Decision | Recommendation |
|---|---|---|
| D1 | Fast Scan parser: `ntfs-ng` vs our own vs disktree's | `ntfs-ng`, pinned, with our own fuzz + parity tests; vendor/fork if it stalls |
| D2 | Alternate data streams (only Fast Scan can see them cheaply) | Exclude non-WOF ADS from Size on Disk in both modes for v1 (keeps parity); Fast Scan flags "has streams" and reports their total inside `<Unknown>` |
| D3 | Files stored inside the MFT record | 0 Size on Disk in both modes (no clusters used), verified by a parity fixture |
| D4 | Hardlink credit | "Alphabetically first path **within the Scan**", for both sizes |
| D5 | Build order | Phase 0 now, then the Scanner process, then Fast Scan |
