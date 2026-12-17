# Benchmark: permissive rivals and ShiftTree on D:

Run on 2026-12-13 by the rivals research session. Every run was **non-elevated** and on a **warm cache**: one warm-up run per tool, then 3 timed runs. Raw output is in `D:\dev\research\bench-out\full` and `...\full2`.

## Machine and volume

- AMD Ryzen 7 6800H (8 cores, 16 threads), 27.7 GB RAM, Windows 11 Home 10.0.26300.
- **D:** NTFS, 4 KiB clusters, 1 TB Crucial T500 NVMe (CT1000T500SSD8), about 788 GB used. About 3.63M files + 384k folders = **4.02M Entries**.
- D: was live. Other sessions were writing to it, so totals drift by up to about 0.6 GiB and about 50 Entries between passes. Compare totals only within a pass.

## Results (median of 3 warm runs)

| Tool (version, mode) | Median wall time | Runs (s) | Peak working set | Entries reported | Size on Disk (GiB) | Logical (GiB) | Notes |
|---|---|---|---|---|---|---|---|
| **dua** 3.1.1, `aggregate` | **5.8 s** | 5.79 / 6.01 / 5.83 | 216 MB | 4,017,223 | 727.16 | – | Full tree held in memory (48 B/Entry + names). Exit code 1 because of 3 access-denied folders |
| **eDirStat** 2.2.0 (built from source), `--benchmark` | 7.7 s | 7.68 / 8.12 / 7.40 | 625–673 MB | 4,017,230 | – (not measured) | 724.12 | Reports **Logical Size only**, with no hardlink dedupe (see edirstat.md) |
| **gdu** 6.0.0, `-n` | 8.6 s | 8.77 / 8.57 / 8.45 | 48–54 MB* | ≈3.89M* | 718.07* | – | *Non-interactive gdu uses `TopDirAnalyzer`, which keeps **only top-level totals**, so its memory is not comparable. Its "usage" on Windows is the **Logical Size** of every hardlink name. Item counts are printed k/M-rounded |
| **disktree-cli** 1.6.0 (built from source), `--json --mode memory --fresh` | 9.7 s | 9.66 / 9.85 / 8.79 | 237 MB | 4,017,062 | 727.16 | 720.93 | Full compact arena. Same Size on Disk as dua |
| **ShiftTree** `walk` example (release, commit `0a2d61f`) | 12.2 s | 13.51 / 11.46 / 12.16 | **1,092 MB** | 4,017,169 | 727.12 | 720.89 | **Skips 12 folders with paths longer than MAX_PATH** (see findings) |

\* gdu figures are not directly comparable, as explained in its Notes.

The ShiftTree Walk Scan's Size on Disk, measured exactly with the research probe (`D:\dev\research\shifttree-probe`, which calls `scan_walk::walk`), was 781,437,926,248 B. dua measured 781,477,665,640 B a few seconds later. The 39.7 MB difference is the 12 long-path folders.

## Findings

1. **ShiftTree's Walk Scan is mid-pack on speed** (12.2 s), about 2× slower than dua (5.8 s) and 1.3× slower than disktree, which uses the same `FileIdExtdDirectoryInfo` listing.
2. **ShiftTree's peak memory is the outlier: 1.09 GB for 4M Entries**, against 216 MB for dua and 237 MB for disktree, which hold full trees too. That is about 270 B per Entry at peak. The likely cause is `TreeBuilder` holding a `RawEntry { name: String, … }` per Entry, plus a `HashMap<u64,u32>` key→id map and a `HashMap<u64, Vec<u32>>` of every file id (for Hardlinks) at the same time as the final Tree arrays (`crates/shifttree-core/src/tree.rs:40-120`). See adopt-permissive.md #5.
3. **Bug: ShiftTree's Walk Scan cannot read folders whose path exceeds MAX_PATH (260).** On D: it reports 12 folders under `D:\DuitFlow\.claude\worktrees\…\node_modules\expo-image-manipulator\…\SDWebImageWebPCoder.framework.dSYM\Contents\Resources` (262+ characters) as "The system cannot find the path specified (os error 3)" and leaves them out. dua and disktree read them. The fix is to open folders through `\\?\` verbatim paths, as dua does (`crates/dua-lib/src/windows.rs:552-640`). Not fixed here, since this session may not modify ShiftTree code.
4. **Size on Disk agrees across the correct tools.** ShiftTree, dua and disktree are within 0.04 GiB (the long-path gap).
5. **gdu and eDirStat are not Size on Disk tools on Windows.** gdu's number is meant to be the Logical Size of every name, but its 718 GiB is *below* every other Logical figure (720.9–724.7). We did not track down why: it may be how the top-level analyzer handles unreadable or flagged rows. eDirStat's 724.12 GiB is the Logical Size of every name.
6. **Entry counts agree** within live-drive drift (4,017,06x–4,017,25x). disktree (files + dirs from its JSON stats) is about 150 lower than the tools measured just before and after it. The cause was not investigated; live-drive change and a different treatment of unreadable folders are both plausible.

## Not benchmarked

- **Elevated modes** (disktree and eDirStat MFT paths): excluded by the non-elevated rule. They need a separate run by the owner with UAC.
- **Cold-cache runs:** not measured. Clearing the standby list needs admin, and a reboot was not an option.

## Exact commands to rerun

Build the two source-only tools and ShiftTree first. disktree pins Rust 1.97, so `+stable` uses the installed 1.100 instead.

```powershell
. D:\ShiftTree\scripts\env.ps1
cargo build --release -p scan-walk --example walk                      # in D:\ShiftTree
cargo +stable build --release -p disktree-cli                           # in D:\dev\research\disktree (commit 8bc10da)
cargo +stable build --release -p edirstat                               # in D:\dev\research\edirstat (commit 63f4439)
```

Release binaries were downloaded with `gh` into `D:\dev\research\bin` and verified:

| File | SHA-256 | Verified against |
|---|---|---|
| `gdu_windows_amd64.exe.zip` (v6.0.0) | `832cf6301fd61fdfabdb363c44bc6c4abd18f44d1a333c9e7620bfe459a79eb5` | the release's `sha256sums.txt` and the GitHub asset digest |
| `dua-v3.1.1-x86_64-pc-windows-msvc.zip` | `0ba10db7bbac50b010d1d11970fe70ef0e8efc27b4dbd46d9b630177bf6375b2` | the GitHub asset digest (dua publishes no checksum file) |

Run the harness. It does one warm-up and N timed runs per tool, samples `PeakWorkingSet64` every 20 ms, and writes a CSV of results:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File D:\ShiftTree\docs\research\rivals\bench.ps1 -Target 'D:\' -Tools walk,dua,gdu,disktree,edirstat -Runs 3 -OutDir D:\dev\research\bench-out\rerun
```

The per-tool command lines the harness uses (see `bench.ps1`):

```text
D:\ShiftTree\target\release\examples\walk.exe D:\
D:\dev\research\bin\dua-3.1.1\dua-v3.1.1-x86_64-pc-windows-msvc\dua.exe -f bytes aggregate --stats D:\
D:\dev\research\bin\gdu-6.0.0\gdu_windows_amd64.exe -n -p -C --no-prefix D:\
D:\dev\research\disktree\target\release\disktree-cli.exe --json --mode memory --fresh --depth 0 D:\
D:\dev\research\edirstat\target\release\edirstat.exe D:\ --benchmark
```

The first pass in this file used an older gdu and dua parser in `bench.ps1`. Their totals here were recomputed from the saved output with the fixed parser now in the script.
