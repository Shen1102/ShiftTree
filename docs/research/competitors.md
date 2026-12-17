# Disk-Space Analyzer Competitive Research

Researched: 2026-12-13. Sources: official sites, READMEs, changelogs and docs, with secondary press where noted. Nothing was decompiled.

Markers:
- **[V]**: verified on a primary source (vendor site, README, changelog, official docs).
- **[S]**: secondary source only (press, aggregator, forum).
- **[U]**: unverified, inferred or general knowledge. Check before relying on it.

Vendor speed numbers are self-reported unless stated otherwise. No independent cross-tool benchmark exists for the Windows MFT tools.

---

## 1. Comparison table

| Tool | Platform | License | Scan technique | Visualization | Standout features | Common complaints |
|---|---|---|---|---|---|---|
| **WinDirStat 2.x** | Windows | GPL-3.0, C++23 [V] | 2.0.1 (Oct 2024): per-drive multithreaded scanning [V]. 2.5.0: optional direct NTFS MFT scanning and hardlink tracking [V]. 2.9.3: faster direct volume scan [V]. 2.10 beta: more than 16 scan threads, fewer seeks on a fragmented MFT [V] | Treemap (incl. Hilbert/Moore layouts), sunburst, flame graph (2.8.0), file-type list [V] | Content-hash duplicate finder (selectable hashes incl. XXH3, sparse hashing for files over 64 MiB) [V]. Hardlink dedupe with hash verification [V]. NTFS compression actions, cleanups, custom commands [V]. CSV/JSON save and load, CLI `/SaveTo` `/SaveDupesTo`, CSV to stdout [V]. Deleted-file recovery for NTFS/exFAT/FAT [V]. MTP, WSL2, S3/Azure Blob/WebDAV scanning (2.10 beta) [V]. Dark mode (2.5) [V]. Offline/cloud-placeholder icons skip downloads (2.6.2) [V]. Logical vs physical size columns [V] | Historically very slow; 1.x went 19 years without an update [S]. Feature-dense UI. The legacy "slow" reputation still dominates reviews [S] |
| **SpaceSniffer** (Uderzo) | Windows (portable) [V][U for OS list] | Freeware, closed source [V] | Not documented. Standard directory walk [U]. Updates the view live as it scans [U] | Animated, zoomable treemap [V] | Tag files in four colors, filter by type/size/date/tag with exclusion syntax, customizable text export [V] | Development appears dormant; latest is 2.2.0.27 with no date shown [V/U]. Slow on huge drives compared with MFT tools [U] |
| **TreeSize Free / Pro** (JAM Software) | Windows | Proprietary. Free edition plus paid Personal/Pro. Pro priced per user, annual; aggregators disagree on price [S] | Free: MFT on local NTFS, otherwise 2 threads. Pro: up to 32 threads, simultaneous scans [V] | Treemap, bars; Pro adds pie and bar charts [V] | Pro: duplicates with optional MD5 and hardlink dedupe [V]. Export to Excel/PDF/HTML/CSV/email [V]. Snapshot and compare with saved index files [V]. Scheduled scans and CLI (`/SCAN`, `/EXCEL`, `/COMPARE`, `/DEDUPLICATE`...) [V]. SharePoint, S3, Azure Blob, WebDAV, SSH, VHDX, MTP [V]. File-type and owner stats [V]. Compression-rate display [V] | Pro is expensive and subscription-priced for business [S]. Free edition is limited. Edition matrix is confusing; sources conflict on CLI availability by edition [S] |
| **DaisyDisk** | macOS 12+ [V] | Proprietary, $9.99 one-time [V] | Not documented. Counts physical space and excludes clones and hardlinks [V]. Claims a 15 s scan vs 6 min for Finder [V vendor] | Sunburst ring [V] | Collector (drag to delete), APFS snapshot discovery and purge, "System Data" breakdown, admin scan for hidden space [V]. Scans Dropbox, Google Drive, OneDrive, Box remotely [V]. Quick Look preview [V] | Mac-only. Deletes are permanent [V]. Little export/CLI [U] |
| **GrandPerspective** | macOS 14+ [V] | GPL; free on SourceForge, $2.99 on App Store [V] | Standard walk [U] | Treemap [V] | Rich coloring (by extension, type, age, depth...), powerful filters (mask or exclude at scan time), saved scans, hardlink awareness, rescan to compare before and after [V] | Dated UI. Mac-only [U] |
| **Filelight** (KDE) | Linux, Windows (MS Store) [V] | GPL-2.0+ [V] | Standard walk [U] | Concentric rings (sunburst) [V] | Delete from view, file-manager integration [V] | Few features beyond visualization: no export or duplicates [U] |
| **QDirStat** (and K4DirStat) | Linux/BSD/macOS; no native Windows [V] | GPL-2 [V] | Standard walk. README doesn't mention multithreading [V] | Tree list with percent bars, plus linked treemap [V] | User-defined cleanup actions, file-type and MIME category stats, file-age stats, cache files for remote scans, dpkg/rpm/pacman package views, "unpackaged files", Btrfs subvolume handling, hardlink discovery [V]. K4DirStat is a separate KDE4 port of KDirStat [V] | Linux-centric. A lookalike site (qdirstat.com) is unaffiliated [V] |
| **ncdu** | POSIX (Linux, BSD, macOS), with a Windows binary [V] | MIT [V] | 2.x (Zig) has opt-in multithreaded scan, e.g. `-t8` (2.5+) [V]. 1.x C is LTS [V] | ncurses list [V] | JSON export and import; binary export with compression (2.6+) for trees larger than RAM [V]. Delete in place [U] | TUI only. Slower than parallel tools by default (gdu bench: ~14 s vs ~3 s cold) [V author bench] |
| **gdu** | Linux, macOS, Windows [V] | MIT, Go [V] | Parallel goroutines tuned for SSD; `--sequential` for HDD [V] | TUI plus `--web` UI (donut, table, treemap) [V] | ncdu-compatible JSON export/import, SQLite or BadgerDB storage with re-read without rescan, trash or delete, `--exclusive-size`, hardlinks counted once, browses archives [V] | TUI; web UI is new [U] |
| **dua-cli** | Linux, macOS, Windows, NetBSD [V] | MIT, Rust [V] | "Parallel by default, will max out your SSD" [V]. Library is now `dua-core`, which jwalk's README points to [V] | TUI list [V] | Interactive multi-stage delete, trash option, ~60 MB per million entries [V] | Dark-terminal-only look [V] |
| **dust** | Linux, macOS, Windows [V] | Apache-2.0, Rust [V] | Parallel walker; `-T` sets threads [V] | Tree with inline bars [V] | Group by file type (`-t`), regex filters, JSON output, apparent size, hardlinks counted once [V] | Non-interactive (no delete). MSVC build needs VCRUNTIME [V] |
| **diskonaut** | Linux, macOS, Windows [V] | MIT, Rust [V] | Walk while you browse [V] | TUI treemap [V] | Explore during scan, delete, tracks space freed [V] | Appears unmaintained: 35 open issues, 13 open PRs, no recent releases visible [V/U] |
| **SquirrelDisk 2** | Windows 10/11, macOS, Linux [V] | AGPL-3.0, native Rust with egui [V]. v1 was Tauri plus pdu [U] | Not documented. Claims "starts instantly, millions of files, modest memory" [V] | Animated sunburst, optional treemap [V] | Collector, secure erase, protected system folders, SSH and rclone cloud scans, CLI with JSON output, context-menu integration, 25 languages, portable [V] | Young v2 rewrite. AGPL [V] |
| **Everything** (voidtools) | Windows [V] | Freeware, closed source [V/U] | Low-level NTFS read plus the USN Journal to stay current across restarts [V]. ReFS supported since 1.4, slower initial index because there is no MFT [S forum]. FAT/exFAT and network via folder indexing [V] | Search list [V] | About 250k files in ~5 s, 1M files ~1 min; ~100 MB RAM per 1M files [V]. 1.5a adds folder size and child/descendant count columns from the index [S] | Not a space analyzer; no treemap [U] |

### 2024-2026 newcomers

| Tool | Platform | License | Technique | Notes |
|---|---|---|---|---|
| **disktree** (Tobi Lütke) | Win/macOS/Linux, x64 and ARM [V] | MIT, Rust + GPUI (GPU UI), rayon [V] | Elevated whole-drive NTFS scan reads the MFT "in one pass ... in large reads". Falls back to a walk using `FileIdExtdDirectoryInfo` [V] | Claims ~3.4 s vs ~20 s for a walk on a 4M-file C: drive. No hardware or method disclosed [V claim, unverified]. Treemap colored by data kind, hatched "reclaimable" tiles (caches, build output), "worth a look" panel with git status, mark-then-review delete, trash, safeguards, read-only SSH scanning [V] |
| **eDirStat 2.0** | Win/macOS/Linux [V] | MIT, Rust/egui; binaries sold on itch.io [V] | Work-stealing walker on crossbeam-deque. MFT read through raw physical handles when elevated [V] | Claims "up to 2.5x" speed-ups with no absolute timings [V claim, unverified]. BLAKE3 7-stage hardlink-aware dedupe, zstd `.edst` snapshots, size-distribution and age plots, bulk trash/delete/link [V]. Windows build needs nightly (`windows_by_handle`) [V] |
| **aSpaceScan** | Windows 10/11 [S] | MIT [S] | Parses MFT; asks for admin only when needed [S] | SourceForge only; source location not confirmed [U] |
| **Canopy** (nathannncurtis) | Windows [S] | ? | MFT/USN [S] | Very early, negligible adoption [S] |
| **WinDirStat 2.x** | (see table) | | | The biggest 2024-2026 market shift: an open-source rival now has MFT scanning, content dedupe and sunburst views |

---

## 2. Best-of features, ranked by user value

Ranking is a judgment call based on how often features appear in competitors' marketing, how they are differentiated, and what users complain about. [U] marks the judgment itself.

1. **Near-instant full-drive scan (MFT read, elevated)** is table stakes. Needs graceful non-admin fallback with a fast parallel walk (disktree, eDirStat, WinDirStat 2.5+).
2. **Fast, honest treemap with drill-down, zoom and breadcrumbs**, including animated zoom (WinDirStat 2.10). Offer sunburst as an alternate view (DaisyDisk, SquirrelDisk, WinDirStat 2.8).
3. **Safe deletion workflow.** Recycle Bin by default, mark-then-review with projected freed space (disktree, DaisyDisk collector), protected system paths (disktree, SquirrelDisk, DaisyDisk).
4. **Cleanup suggestions and "reclaimable" highlighting**: caches, build output, `node_modules`, temp, old installers, Windows Update leftovers, shown as hatched tiles or a "worth a look" panel (disktree, gdu web UI cleanup highlighting, WinDirStat cleanups).
5. **Correct size accounting.** Logical vs allocated size, hardlinks counted once, NTFS compression, sparse files, reserved/metadata space explained, cloud placeholders (OneDrive "online-only") shown as zero-on-disk and never hydrated by a scan (WinDirStat 2.6.2 avoids downloads for icons).
6. **File-type and category breakdown** by extension and semantic category (video, code, git, caches), with color legend and click-to-filter (WinDirStat, QDirStat, dust `-t`, disktree).
7. **Snapshots and compare-over-time** ("what grew since last week?") is rare. Only TreeSize Pro (paid), GrandPerspective (rescan) and eDirStat (`.edst`) have it partially [V].
8. **Content-verified duplicate finder.** Size, then partial hash, then full hash (BLAKE3/XXH3), hardlink-aware, with optional replace-with-hardlink.
9. **Export and CLI/automation.** CSV/JSON export, headless CLI for scripting and admins, ncdu-compatible JSON import/export (gdu shows this works) [V].
10. **Filters and search.** Include/exclude, regex, size/age filters, live filtering of the treemap (SpaceSniffer, GrandPerspective, WinDirStat 2.6).
11. **Network shares, NAS and other filesystems.** Fast SMB, exFAT/FAT, ReFS (no MFT, so use the USN journal plus a parallel walk), WSL2 (WinDirStat 2.10 beta), removable drives [V].
12. **Live updates via the USN journal**, so the view stays current after deletes or rescans of only changed paths (Everything's model) [V].
13. **Age/staleness views** (file age stats in QDirStat, last-modified ranking in disktree, age-vs-size plots in eDirStat).
14. **Low memory at 10M+ files.** Compact interned names, ncdu binary export for trees larger than RAM.
15. **Licensing advantage.** Free for commercial use, a strong wedge in IT/MSP markets where rivals charge businesses.
16. Nice-to-haves: dark mode, portable mode, Explorer context-menu, remote SSH scan (disktree, SquirrelDisk, TreeSize Pro), cloud-bucket scan (WinDirStat 2.10, TreeSize Pro), deleted-file recovery (WinDirStat 2.9; niche and risky).

---

## 3. Scan techniques

### 3.1 Technique options on Windows

| Technique | Speed | Gets file sizes? | Privilege | Filesystems | Notes |
|---|---|---|---|---|---|
| **Raw $MFT read**: open `\\.\C:`, read the boot sector, locate the $MFT data runs, read the MFT in large sequential chunks, apply update-sequence fixups, parse FILE records ($STANDARD_INFORMATION, $FILE_NAME, $DATA, $ATTRIBUTE_LIST) | Fastest. One sequential pass, parallel decode possible. disktree claims ~3.4 s for 4M files [V claim] | Yes: real and allocated size from $DATA, including non-resident and compressed/sparse info | Admin (volume handle) | NTFS only | disktree, eDirStat, WinDirStat 2.5+, TreeSize Free. Must handle $ATTRIBUTE_LIST (extension records), hardlinks (multiple $FILE_NAME, so count once), ADS (extra named $DATA), reparse points, and a fragmented MFT (WinDirStat 2.10 optimizes seeks) [V] |
| **`FSCTL_ENUM_USN_DATA`** (MFT enumeration via ioctl) | Very fast; Everything-style | **No.** `USN_RECORD_V2/V3` carries FRN, parent FRN, name and attributes but not size [U, per MS struct docs]. Sizes need a second pass | Admin | NTFS (doc says "volume must be NTFS"); USN records also on ReFS [V] | Good for the name and parent tree. Pair with raw $MFT or per-file queries for sizes |
| **USN journal `FSCTL_READ_USN_JOURNAL`** | Incremental | No (reasons only) | Admin | NTFS, ReFS | For live updates and "what changed since snapshot", with a cached index. Must handle journal wrap or ID change by falling back to a full rescan [U]. ReFS Dev Drives buffer USN writes, causing a delay [S] |
| **Parallel directory walk using `NtQueryDirectoryFile` / `GetFileInformationByHandleEx(FileIdExtdDirectoryInfo / FileFullDirectoryInfo)`** with large buffers | Medium. Limited by IOPS, much better on NVMe with many threads | Yes (EndOfFile, AllocationSize in dir info) | User | All, incl. SMB, ReFS, FAT, exFAT | disktree uses `FileIdExtdDirectoryInfo` for its walk path [V]. Batch directory enumeration avoids per-file `stat` [U] |
| **`FindFirstFileExW` + `FIND_FIRST_EX_LARGE_FETCH`, `FindExInfoBasic`** | Medium-slow | Yes (logical only; allocated needs an extra call) | User | All | Baseline. What Rust `std::fs::read_dir` uses [U] |
| **Raw ext4/Btrfs reading** | Fast | Yes | root | Linux | Out of scope for Windows-first |

### 3.2 Conclusion for a Rust Windows-first app

1. **Primary path (elevated, NTFS):** Read and parse the raw $MFT yourself (sequential large reads, multithreaded record decoding, parent-FRN to tree build in one pass). This is the only approach that gets names, parents, logical and allocated sizes, attributes and hardlink counts in a single pass. Publicly claimed results (disktree, eDirStat) suggest large gains over a walk, but the claims are unverified. Build a reproducible benchmark harness.
2. **Fallback (non-admin, ReFS, FAT/exFAT, SMB, single folders):** A work-stealing parallel walker using `NtQueryDirectoryFile` or `GetFileInformationByHandleEx` directory-info classes with large buffers (not `std::fs::metadata` per file). Tune thread count by media: high for NVMe/SMB latency hiding, low or sequential for HDD (gdu's `--sequential` lesson) [V].
3. **Freshness:** Persist the scan (compact snapshot format such as zstd) and read the USN journal from the saved USN on the next launch for near-instant re-open and "what changed" diffs. That enables snapshots and compare.
4. **Elevation UX:** Either prompt, or use a small elevated helper or service (Everything's service model) so the UI runs un-elevated [V for Everything].
5. **Correctness:** Hardlinks once, cloud placeholders (`FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS` / `RECALL_ON_OPEN` / `OFFLINE`) never opened or hydrated, compressed and sparse files shown as allocated vs logical, NTFS reserved and metadata space reported.

---

## 4. Rust crates

| Crate | Purpose | License | Notes |
|---|---|---|---|
| **`ntfs`** (Colin Finck) | Pure-Rust NTFS 3.x reader, `no_std`+alloc, no unsafe [V] | MIT/Apache-2.0 [V] | Resident and non-resident attributes, attribute lists, sparse data, index iteration, $Upcase [V]. No compression, encryption, reparse points, journaling or caching [V]. Designed for path lookups and file reads, not bulk MFT sweeps. Consider it a reference or for record parsing, but a custom bulk reader is likely faster [U] |
| **`mft`** (omerbenamram) | Parses an offline `$MFT` file; `mft_dump` CLI [V] | MIT/Apache-2.0 [V] | Forensics-oriented: also parses $UsnJrnl:$J, $I30, $LogFile, $Secure:$SDS, $Boot. ~30 ms for 13k records [V]. Useful parser reference and test oracle; it doesn't read live volumes itself [V] |
| **`ntfs-reader`** (0.6.0) | Reads a live volume's $MFT into memory plus a USN journal reader [V] | MIT/Apache-2.0 [V] | `Mft::new` uses ~1 KiB/file, `new_compact` 30-70% less, chunked `MftScan`, path cache, deleted-file recovery, ADS. No compressed or encrypted streams. Admin; exact `\\.\C:` path [V]. **Closest off-the-shelf fit; evaluate first.** |
| **`usn-journal-rs`** (0.5.0) | USN journal iterator plus MFT enumeration iterator, FID to path resolution, privilege checks [V] | MIT [V] | Windows-only (x86, x64, ARM64 MSVC) [V]. Likely wraps `FSCTL_ENUM_USN_DATA` / `FSCTL_READ_USN_JOURNAL` [U, check source]. Good for the incremental-update layer |
| **`usnrs`**, **`usn-parser`**, **`ntfs-core`** | USN parsing (offline / CLI) [S] | various | Secondary options |
| **`windows`** (windows-rs, 0.62.x) | Official Win32 bindings: `DeviceIoControl`, `FSCTL_ENUM_USN_DATA` (`windows::Win32::System::Ioctl`, value 590003) [V], `FSCTL_READ_USN_JOURNAL`, `FSCTL_QUERY_USN_JOURNAL`, `FSCTL_GET_NTFS_VOLUME_DATA`, `GetFileInformationByHandleEx`, `SHFileOperationW`/`IFileOperation` for Recycle Bin | MIT/Apache-2.0 | Cargo feature is `Win32_System_Ioctl` by the crate's convention [U]. Use `windows-sys` for zero-cost raw FFI in hot paths [U] |
| **`ntapi`** / `windows-sys` `Wdk` | `NtQueryDirectoryFile` for fast batch enumeration | | [U] |
| **`jwalk`** | Parallel (rayon) sorted streaming walker [V] | MIT [V] | ~4x `walkdir` for sorted results with metadata [V]. **Now archived/unmaintained**; README points to `dua-core` [V]. Parallel per directory only [V] |
| **`ignore`** (BurntSushi) `WalkParallel` | Multi-threaded walker with per-thread visitor API, no ordering guarantee [V] | MIT/Unlicense | Respects .gitignore by default (disable for disk analysis) [V]. Battle-tested via ripgrep and fd [U] |
| **`walkdir`** | Single-threaded reference walker | MIT/Unlicense | Baseline [V via jwalk README] |
| **`dua-core`** (from dua-cli) | Parallel disk-usage traversal library [V] | MIT | Successor pointed to by jwalk [V] |
| **`rayon`**, **`crossbeam-deque`** | Work-stealing parallelism | MIT/Apache | Used by disktree (rayon) and eDirStat (crossbeam-deque) [V] |
| **`trash`** | Move to Recycle Bin, cross-platform | MIT | Used by eDirStat [V] |
| **`blake3`**, **`xxhash-rust`** | Duplicate hashing | | eDirStat (BLAKE3), WinDirStat (XXH3) [V] |
| **`zstd`** | Snapshot compression | | eDirStat `.edst` [V] |
| **GUI**: `egui/eframe`, `gpui` | | | eDirStat and SquirrelDisk 2 (egui), disktree (GPUI) [V] |

### Walker benchmarks (author-published)

gdu README: 90 GB, ~100k dirs / 400k files, SSD, hyperfine, Linux [V]. Cold cache is in seconds. The warm column is shown unlabeled on the page and is likely milliseconds [U].

| Tool | Cold (s) | Warm |
|---|---|---|
| gdu `-npc` | 3.263 | 236.3 |
| diskus | 3.049 | 182.5 |
| pdu | 3.529 | 193.8 |
| dust | 3.655 | 364.0 |
| dua | 3.715 | 440.2 |
| du -hs | 14.497 | 736.3 |
| ncdu | 14.110 | 1347.0 |

Takeaway: all parallel walkers (Go or Rust) are within about 20% of each other cold, and roughly 4x faster than single-threaded tools. The walker library matters less than the syscall strategy and the MFT path. pdu publishes benchmarks only as charts [V]. jwalk claims ~4x walkdir [V]. On Windows, MFT tools claim another 3-6x over a parallel walk (disktree: 3.4 s vs ~20 s walk) [V claim].

---

## 5. Sources

**WinDirStat**
- https://github.com/windirstat/windirstat
- https://github.com/windirstat/windirstat/releases
- https://raw.githubusercontent.com/windirstat/windirstat/master/CHANGELOG.md
- https://blog.windirstat.net/20241016/windirstat-2-0-1-released/
- https://alternativeto.net/news/2026/1/windirstat-2-5-adds-dark-mode-ntfs-mft-scanning-improved-search-and-new-file-actions [S]

**Other GUI tools**
- SpaceSniffer: http://www.uderzo.it/main_products/space_sniffer/
- TreeSize: https://www.jam-software.com/treesize/features.shtml, https://manuals.jam-software.com/treesize/EN/command_line_opt.html, https://www.jam-software.com/treesize/prices.shtml
- DaisyDisk: https://daisydiskapp.com/
- GrandPerspective: https://grandperspectiv.sourceforge.net/
- Filelight: https://apps.kde.org/filelight/
- QDirStat: https://github.com/shundhammer/qdirstat
- SquirrelDisk: https://github.com/adileo/squirreldisk

**CLI tools**
- ncdu: https://dev.yorhel.nl/ncdu
- gdu: https://github.com/dundee/gdu
- dua-cli: https://github.com/Byron/dua-cli
- dust: https://github.com/bootandy/dust
- diskonaut: https://github.com/imsnif/diskonaut
- pdu: https://github.com/KSXGitHub/parallel-disk-usage

**Everything**
- https://www.voidtools.com/faq/
- ReFS and USN forum threads [S]: https://www.voidtools.com/forum/viewtopic.php?p=70634, https://www.voidtools.com/forum/viewtopic.php?p=48023

**Newcomers**
- disktree: https://github.com/tobi/disktree; https://pbxscience.com/disktree-shopify-founders-open-source-disk-cleaner-scans-4-million-files-in-3-4-seconds/ [S]
- eDirStat: https://docs.rs/crate/edirstat/2.0.0, https://github.com/xangelix/edirstat
- aSpaceScan: https://sourceforge.net/projects/spacescanspacescan/ [S]
- Canopy: https://awesome.ecosyste.ms/projects/github.com%2Fnathannncurtis%2Fcanopy [S]

**Rust crates and Windows APIs**
- https://github.com/ColinFinck/ntfs
- https://github.com/omerbenamram/mft
- https://docs.rs/crate/ntfs-reader/latest/source/README.md
- https://docs.rs/usn-journal-rs
- https://github.com/Byron/jwalk
- https://docs.rs/ignore/latest/ignore/struct.WalkParallel.html
- https://microsoft.github.io/windows-docs-rs/doc/windows/Win32/System/Ioctl/constant.FSCTL_ENUM_USN_DATA.html
- https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_enum_usn_data
- https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ns-winioctl-mft_enum_data_v1
- https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ns-winioctl-usn_record_v2 (record fields; size absence is noted as [U] above, check it)
