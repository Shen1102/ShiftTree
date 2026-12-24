# Size on Disk is the default size

Sizes shown are Size on Disk by default (Logical Size is a toggle), because that is the space a user gets back by deleting. Hardlinked files count once, compressed and sparse files show their real allocation, and Cloud Placeholders count as zero and are never hydrated by a Scan.

## Amendment (2026-12-13): exact rules

Decided after the rival study ([feature-adoption.md](../research/feature-adoption.md), D2–D4):

- **Alternate data streams** are not counted in Size on Disk in either scan mode, because a Walk Scan cannot see them cheaply and Fast/Walk parity is our main correctness test. Fast Scan flags files that have named streams and reports their total inside `<Unknown>`. The exception is `WofCompressedData` (CompactOS / `compact /exe`): it *is* the file's real allocation and is always used.
- **Files stored inside their MFT record** (resident data) use no clusters and count as 0 Size on Disk in both modes. ReFS keeps tiny files inside its file table too, and they count as 0 as well.
- **Hardlinks** are credited once, for both Size on Disk and Logical Size, to the alphabetically first path *within the Scan*, so a Scan of one folder never shows a linked file at 0 just because its first name lies elsewhere.
