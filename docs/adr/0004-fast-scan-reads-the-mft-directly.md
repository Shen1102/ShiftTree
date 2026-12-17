# Fast Scan parses $MFT directly; Walk Scan is the fallback

On NTFS with admin rights we read `$MFT` from the raw volume with large sequential reads and parallel record decoding, building the Tree from parent references in one pass — the only source that yields names, parents, both sizes and hardlink counts at once. `FSCTL_ENUM_USN_DATA` alone was rejected because its records carry no sizes. Everything else (no admin, ReFS, exFAT/FAT, SMB) uses a work-stealing parallel Walk Scan.

## Consequences

- Fast Scan and Walk Scan must produce identical totals on the same folder; this is our main correctness test.
- The MFT parser is fuzzed and the scan path forbids `unwrap()`.

## Amendment (2026-12-13): use `ntfs-ng` for parsing

After the rival study ([feature-adoption.md](../research/feature-adoption.md), D1) we no longer write the `$MFT` parser from scratch. Fast Scan uses `ntfs-ng` (MIT OR Apache-2.0, the parser behind eDirStat; fuzzed, live-tested, no dependencies) for record parsing, the `$MFT` read engine and path resolution, with a ShiftTree-specific size Projection. The version is pinned exactly and covered by our own fuzz and parity tests; if upstream stalls we vendor or fork it. disktree's MIT `mft.rs` is the fallback. Reads cover only in-use records, run in parallel on SSD/NVMe and in disk order on drives with a seek penalty, and torn records are rejected and their folder marked as partially scanned.

"Identical totals" in the parity test is defined by ADR 0007's rules, under which named alternate data streams are excluded from both modes.

## Amendment (2026-12-13): how it is built

- **Scope:** Fast Scan reads whole NTFS drives only. A folder, or a drive that is not NTFS, gets a Walk Scan. If the user declines UAC, or a Fast Scan fails, the app runs a Walk Scan instead and says why in one line.
- **What is read:** only in-use records (from `$MFT`'s own `$BITMAP`). Up to 8 threads on SSD, 2 on drives with a seek penalty. Damaged and unreadable records are skipped and reported as "N damaged records". Windows' metadata files (records 0–15 and everything under `$Extend`) are not shown. Files whose folder record is gone go to `<Orphaned files>`.
- **Gap fills:** `$MFT` alone cannot give everything exactly, so after the read the Scanner asks Windows the same way the Walk Scan does, and only for the files that need it. Large files with no clusters (WOF/CompactOS) and records whose size comes only from the name index get their size from `GetCompressedFileSizeW`. Names that are not valid Unicode get their exact UTF-16 form by listing their folder again.
- **Not yet:** counting `$MFT` and other metadata as `<Unknown>`, a live preview while scanning, and badges on partly scanned folders.
- **Expected differences from a Walk Scan of a whole drive** (C:, 2026-12-13, `scripts/fast-scan-compare.ps1`):
  - Folders the Walk Scan cannot open without admin rights, such as `System Volume Information` with its shadow copies (4.75 GiB on C:). The Fast Scan sees inside them.
  - Files open for writing: logs, temp files, `-wal` files. Windows updates the size in the folder listing only when the file is closed, so the Walk Scan reports the old size, often 0. The Fast Scan reads the current size from the file's own record (about 200 MiB on C:).
  - OneDrive files kept on this device carry the cloud tag but use their space. They count as Cloud Placeholders only when they hold fewer clusters than their length.
