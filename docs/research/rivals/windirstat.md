# WinDirStat 2.x: design notes (copyleft rival)

Studied: 2026-12-13. Source: official repository `github.com/windirstat/windirstat`, shallow clone of `master` at a commit dated 2026-12-12 (2.10 in development), plus its CHANGELOG, README and GitHub issues. Not built or run.

**Clean-room note.** WinDirStat is GPL. This note describes behaviour and design in my own words, so that ShiftTree (MIT OR Apache-2.0) can build features independently. It contains no code, no paraphrase of code, and no file or line references. See [ADR 0001](../../adr/0001-copyleft-code-is-ideas-only.md). Terms follow [GLOSSARY.md](../../../GLOSSARY.md).

## Licence

- GPL-3.0-or-later since 2.9.2. Earlier 2.x releases were GPL-2.0. The README says parts of the source are also available under more lenient terms, but it does not say which. Treat all of it as GPL.
- Logo: CC BY 3.0.
- One component is credited as adapted from MIT-licensed work: the Hilbert and Moore treemap layouts come from the Hasso Plattner Institute's "hilbert-moore-treemap-layouts-prototype" (`github.com/varg-dev/hilbert-moore-treemap-layouts-prototype`). ShiftTree can use that upstream MIT source directly, with attribution, without going through WinDirStat.

## Architecture

- C++23 desktop app. In 2.9 it moved off MFC onto plain Win32 and GDI, which shrank the executable. Builds for x86, x64 and ARM64. Supports Windows 7 through Server 2025. Ships through the Store, MSI, WinGet, Chocolatey, Scoop and a portable zip.
- One process. There is no separate Scanner. Elevation means restarting the whole app elevated ("Run Elevated", plus an optional auto-elevate setting). Scan settings are carried across the restart. That restart path has caused several crash reports (see Weaknesses).
- Scan sources are pluggable "finders": the NTFS MFT reader, a basic directory walker, MTP devices, WSL 2 distributions (through a helper inside the distro), and cloud object stores (S3-compatible, Azure Blob, WebDAV) that list metadata only.
- The model is a tree of heap-allocated item objects. Item kinds include drive, folder, file and pseudo items: `<Free Space>`, `<Unknown>`, `<Hardlinks>`, an optional `<Files>` grouping node, and "My Computer" when several roots are scanned. Views (tree list, extension list, treemap, sunburst, flame graph, Largest Files, duplicates, search, permissions, storage analytics, file watcher) are panes over that one model.

## Scan technique

### Fast path: NTFS MFT read (elevated, local NTFS)

- Opens the raw Volume unbuffered with overlapped I/O, and gets the NTFS volume data (record size, cluster size).
- Gets the list of `$MFT` extents by asking the file system for the retrieval pointers of `$MFT`'s `$DATA` stream. It does not decode record 0's run list itself.
- Sizes a flat table with one slot per MFT record, based on the total extent length.
- **Parallelism by extent.** Each MFT extent is read and decoded by its own task in a parallel loop. Each task reads 4 MiB chunks and decodes the records inline. It applies update-sequence fixups, checks that the sequence word matches at every sector end, and skips the record if any does not match. Torn records are rejected, not trusted.
- **HDD awareness.** It queries the storage device's seek-penalty property. On rotating media it reads the extents one after another, sorted by disk position, so a fragmented MFT is read in a single sweep. On SSDs it reads extents concurrently. That was a 2.10 change.
- **Per-extent partitions.** Each extent task fills its own name arena (one contiguous UTF-16 buffer), its own parent-to-children map, and its own list of extension-record fragments. When every task has finished, the fragments are merged into the base-record table and the child maps are combined. Each partition's memory is freed as soon as it has been merged.
- Base records write straight into their own slot of the table, so the hot path takes no locks.
- What it keeps from each record: modified time and attributes from `$STANDARD_INFORMATION`; every long `$FILE_NAME` (8.3 short names and `.`/`..` are skipped), each added as a child of its parent folder, so every Hardlink name appears; logical and allocated size of the unnamed `$DATA`; and the reparse tag.
- Named data streams (ADS) are inspected for only two cases: Windows Overlay Filter compression (below) and a Dropbox "ignored" marker stream, which can be used to exclude items. **Other ADS are not counted.**
- After the table is built, the tree is assembled lazily: each folder enumerates its children from the parent-to-children map, the same way a directory walk would. Folders, not records, drive the tree, so records that do not chain back to the root never appear. Damaged or missing child records mark the folder as a **partial** scan instead of failing the whole Scan.
- Cancellation and pause are checked between chunks and while waiting on I/O.

### Fallback: directory walk

- Uses the native directory-query call with a 4 MiB buffer for local Volumes and 64 KiB for network ones. It asks for the "id + full directory information" class, which carries file IDs (needed for Hardlink detection). If the file system rejects that class, it falls back to the class without IDs and remembers this for the Volume.
- A pool of scan threads, "Scanning Threads" in settings, with the limit raised above 16 in 2.10. Remote sources are clamped to at most 4 threads and MTP to 1.
- Allocation fix-ups:
  - If a record reports zero allocation but the file is larger than one cluster, or is flagged sparse or compressed, it asks for the compressed file size. It skips this on UNC paths, because some redirectors block on the call.
  - If the allocation exceeds the Volume's capacity (for example WSL pseudo-files over a share), it treats the allocation as zero.
  - If the logical size is zero but allocation is non-zero, it opens the file to read the real length.

### Tree storage and memory per Entry

- Each item is one heap object. It holds a vtable and tree-list base, a parent link, atomic physical size, logical size and last-change time, a 64-bit index (the MFT reference or file ID), a 32-bit type-and-flags word, 16-bit attributes and a 16-bit name length, with the UTF-16 name stored inline after the object. Containers also carry a child vector, atomic file, folder and job counters, and scan timing.
- **Rough estimate, not measured:** about 70–90 bytes per file plus 2 bytes per name character, and about 50 bytes more per folder, plus allocator overhead. That is two to three times ShiftTree's planned ~32 B per Entry plus a string pool ([ADR 0005](../../adr/0005-treemap-layout-in-rust-rendered-with-webgl2.md)). The 2.9 and 2.10 changelogs repeatedly cite memory reductions, and "laggy after scan" issues came down to memory and UI cost.
- Sizes roll up with atomic adds on every ancestor ("upward add"), so they are correct while the scan is still running.

## Size accounting

- **Physical vs logical.** Both are columns. Physical is the default for sorting and the treemap. A "use logical size for treemap" option exists. This is the same split as ShiftTree's Size on Disk and Logical Size ([ADR 0007](../../adr/0007-size-on-disk-is-the-default.md)).
- **Compressed and sparse (NTFS LZNT1).** When the `$DATA` attribute is flagged compressed or sparse, physical size comes from the "total allocated" field. Otherwise it is the allocated length.
- **WOF / CompactOS compression.** Files compressed by the Windows Overlay Filter (CompactOS, `compact /exe`) keep their real data in a named stream called `WofCompressedData`, while the unnamed `$DATA` looks sparse and nearly empty. WinDirStat takes physical size from that stream's allocation and marks the file compressed. **This matters on almost every Windows 10/11 system drive** and is an easy correctness win (see adopt list).
- **Resident (in-MFT) files** count a tiny non-zero physical size: the stream length rounded up to 8 bytes.
- **ADS.** Not counted, apart from the WOF stream.
- **Hardlinks.** This happens after the scan, and is optional ("Process Hardlinks"):
  - Every file whose index appears under more than one name is flagged as a Hardlink. Its physical size is removed from all of its parent folders.
  - The size is then credited once, using the largest size seen among the names, to a pseudo `<Hardlinks>` folder at the drive root. That folder groups names into 20 "Index Set" buckets, chosen by index modulo 20, and then one "Index N" folder per linked file listing its names.
  - Net effect: folder totals exclude every Hardlinked file, and the drive total includes each one once. This is a different policy from ShiftTree's glossary rule, which credits the alphabetically first path (see the adopt list). The walk does not descend into reparse points or WSL trees when collecting indexes, because those indexes could belong to another Volume.
- **Reparse points.** Junctions, directory symlinks, file symlinks and volume mount points can each be excluded. "Follow volume mount points" is a separate option. Cloud reparse points get a cloud flag.
- **Cloud files.** Logical size is shown. Physical size is whatever the file system reports. Since 2.6.2 the icon fetch avoids hydrating them, after OneDrive downloads were triggered just by browsing (issue #416). Duplicate detection skips cloud-flagged files by default and warns once per scan.
- **`<Free Space>` and `<Unknown>`.** Optional pseudo files at each drive root. Unknown is "used space minus everything scanned", recomputed against the same free-space reading. It makes the drive total reconcile with the Volume, and gives a home to space hidden by access-denied folders.
- **Incomplete-scan markers (2.10).** Branches that could not be fully read are flagged, and the flag is propagated up. Reports note it, and command-line save modes exit with a non-zero code even when a report was written.

## Visualisation

### Treemap

- Layouts: "Rows" (the classic KDirStat-style slice layout and the default), Squarified, Hilbert and Moore. Hilbert and Moore are space-filling-curve layouts that keep sibling order and keep neighbouring items stable when sizes change.
- **Cushion shading.** This is the technique published by van Wijk and van de Wetering. Each nesting level adds a parabolic ridge to a per-rectangle surface, and the ridge height shrinks geometrically with depth. Pixels are then lit by a directional light plus ambient light. The tunable parameters are brightness, saturation, height (H), scale factor (F), ambient light (Ia) and light-source X/Y. Defaults are roughly H 0.38, F 0.91, Ia 0.13, with the light from the top left. There are presets: Classic, Calm, Flat, Pastel and High Contrast. When height or scale reaches zero, it falls back to flat fill.
- Rendering is on the CPU, per pixel, into a 32-bit bitmap. Large cushions are filled in parallel.
- Optional grid lines. Optional folder frames with name headers (SpaceSniffer style), drawn only when the folder rectangle is above a minimum edge length. Optional extension or file-name labels on leaves, with contrast-aware text.
- **Colours.** By extension. The 18-colour palette is normalised to equal brightness so shading stays even. Extensions are ranked by total size, and colours are assigned in that order (the extension list doubles as the legend). Free space is drawn darker and Unknown brighter.
- **Tiny items.** Children are laid out in integer pixel rectangles. A child whose rectangle comes out empty is simply not drawn, so its area disappears into rounding and the neighbours absorb it. There is a "max depth" setting.
- Hit-testing uses an index that stores, for each non-leaf, only the area it owns exclusively, so memory does not grow with depth.
- Animated zoom (2.10) for the treemap, sunburst and flame graph, with a configurable length.

### Sunburst

- Rings by depth, with a configurable maximum depth. Children are sorted by size. Once a child's sector would be narrower than a minimum stroke or hit width, it and all smaller siblings are merged into one muted "residual" sector, which keeps the parent's proportions correct.
- **Labels.** Labels curve along arcs, are kept upright in whichever half-circle has room, and use radial text for outer leaves. A density budget gives folder labels priority over file labels, because folder context is the navigational value of a sunburst.
- Free and unknown space get labelled sectors (2.9).

### Flame graph (icicle)

- Added in 2.8. A top-down icicle: one row per depth, widths proportional to size, children left to right by size.
- A sticky header shows breadcrumb rows for the ancestors of the zoom root. Each ancestor keeps at least one pixel, and when space runs out, the ancestors nearest the zoom root are the ones kept.
- Cumulative rounding: widths are computed from running totals, so sub-pixel slivers carry forward instead of vanishing, and the last child absorbs any mismatch between parent and child totals.
- Visible depth depends on width. The view scrolls vertically.

### Other views

- **Largest Files**: a top-N list, updated incrementally during the scan.
- **Extension list** with totals.
- **Search**: by name or regex, size range, item type and owner, with totals for the results.
- **Permissions**: inspects ACL entries.
- **Storage Analytics**: estimates storage-tier cost by file modification age.
- **File Watcher**: a live change log with regex path filters.

## Duplicate finding

- Opt-in at scan time ("Scan for duplicate files"), and it runs **during** the scan on the scan worker threads.
- **Stages:**
  1. Bucket by logical size. When the second file of a size arrives, both are queued for hashing.
  2. Hash the first 4 KiB.
  3. Among files whose 4 KiB hashes collide, hash the first 1 MiB.
  4. Among those, hash the whole file.
  - Files small enough to be fully covered by an earlier stage stop there.
  - A per-file "level done" flag is claimed under a lock before the unlocked read, so two workers never read the same file twice.
  - The matching key is (size, digest).
- **Sampled mode** (optional, 2.9): for files over 64 MiB, the last stage reads the first 1 MiB plus three evenly spaced 1 MiB blocks ending at end-of-file, instead of the whole file. Such groups are labelled **"Probable duplicates"**, and actions that need certainty, such as replacing with a hardlink, are refused for them.
- **Hash algorithm.** XXH3-64 by default. MD5 and the SHA family (through the Windows crypto API) are selectable, with digests truncated to 16 bytes. Hash state is per thread and reused.
- **Unreadable files** are flagged and drop out of the matching.
- **Results** stream into a duplicates tree: one group per hash, labelled with the digest and the set of extensions in it, with the files beneath.
- **Hardlink awareness: probably none at matching time.** I found no check that excludes names of the same file, so a Hardlinked file would likely show up as its own duplicate. Unverified.
- **Replace with hardlink.** Only on settled, non-sampled groups: the first selected file in each group is the source, and the others become links to it. 2.10 added verification of every file stream before replacing, after a bug in 2.9 where links overwrote files across groups.

## Cleanup and delete UX

- **Delete:** to the Recycle Bin or permanently, each with its own optional warning prompt. 2.10 allows queuing more deletions while one is running. Unscanned or replaced files are protected during deletion, and read-only files are handled.
- **Built-in cleanups:** empty the Recycle Bin, disable hibernation, remove shadow copies, DISM component cleanup and reset base, remove Mark-of-the-Web, set folder dates from their contents, NTFS and WOF compression, make files sparse, "Remove Empty Folders" (which never enters reparse points, after a 2.9 bug that could delete reparse targets), and create hardlinks from duplicates.
- **User-defined cleanups:** any number of command templates run against the selection (shell or PowerShell).
- **Refresh** of the affected items after an action. Stale results after emptying the Recycle Bin were a bug fixed in 2.10.
- There is no protected-system-path list like SquirrelDisk's. Safety relies on prompts, the Recycle Bin and "review in Explorer first" advice.

## Filters

- **Scan-time excludes:** hidden or protected (system) files and folders, junctions, symlinks and mount points, the Dropbox-ignored marker, include/exclude lists for folders and files (optional regex), minimum size with a comparison operator, and maximum age with a comparison operator (2.9).
- **Post-scan:** the Search dialog, and the extension list as a filter.

## Export, CLI, settings

- **Save and load** the whole scan as CSV or JSON. This acts as a manual snapshot: reopen with `/LoadFrom`. Malformed files were hardened against in 2.9 and 2.10.
- **CLI:** `/SaveTo <file> <targets>`, `/SaveDupesTo`, `/SavePermsTo` (write a report, then exit), CSV to standard output (2.10), and a non-zero exit code when the scan was incomplete.
- **Settings:** a large set covering all the above, plus treemap style presets, fonts and toolbar scale, dark mode, a portable INI mode (forced by renaming the executable to `-portable.exe`), the Explorer context menu (folder and folder background), language and process priority. Cloud credentials are kept in Windows Credential Manager.

## Known weaknesses (issue tracker themes)

From the most-commented issues and the open backlog, 2026-12-13:

1. **Post-scan freezes and UI lag on big drives** (#143, #151, #93): the UI froze or dragged the whole desktop's frame rate down after large scans. The fixes were memory and UI work in 2.2. The cause is heavy per-item objects and GDI list and treemap cost at millions of items.
2. **Elevation path crashes** (#264, #348): crashes when restarting elevated, or right after, in the first Fast Scan releases. Users have also asked for a privileged scanning service (#780, open). This validates [ADR 0003](../../adr/0003-scanner-is-a-separate-process.md).
3. **False duplicates** (#267, #368): early 2.x grouped files on a partial hash and showed them as duplicates, so videos with identical openings, or even different sizes, were grouped. It was fixed by staged hashing, and sampled matches are now labelled "probable". Lesson: never show a match as a duplicate unless the whole file was hashed, or label it plainly.
4. **Cloud hydration** (#416): browsing OneDrive folders in the tree triggered downloads, because icons were fetched from the shell. Lesson: never ask the shell for icons, thumbnails or properties of a Cloud Placeholder.
5. **Hardlink accounting bugs** (#340 and the 2.9 changelog): wrong sizes after refresh or removal, and the overwrite bug when creating hardlinks.
6. **Long-open feature requests** show the gaps:
   - **diff against a previous scan** (#104, open since 2.0) and a "Biggest Changes" tab proposal (#768): ShiftTree's Snapshots and Comparison.
   - a file-type panel that follows the selected folder (#719)
   - a path tooltip on hover (#734)
   - treating archives as folders (#785)
   - reading offline MFT dumps (#406)
   - a less heavy folder-frame look (#777)
7. **Feature density.** The UI is crowded, and many prompts are configured on a separate settings page (#697). The "slow" reputation from 1.x still shapes reviews.
8. **Network shares** (#112): a scan appeared to stop early on a NAS, caused by access-denied folders and NAS snapshot folders. Users need clearer reporting of what was skipped and why.

## What ShiftTree should take from this (summary)

Treat these as ideas and behaviour to rebuild from these notes, never as code. Ranked across all rivals in [adopt-copyleft.md](adopt-copyleft.md).

- WOF-compressed sizes, from the `WofCompressedData` stream.
- Seek-penalty-aware MFT reading: extents in disk order on HDDs, in parallel on SSDs.
- Partial-scan markers that propagate upward, plus a CLI exit code.
- An `<Unknown>` pseudo Entry so totals reconcile with the Volume.
- Staged hashing for duplicates, with "probable" labelling for sampled matches.
- Residual-sector handling in the sunburst, and cumulative rounding in the flame graph.
- Hilbert and Moore layouts, taken from the MIT upstream, for stable treemaps across Comparisons.
- Cushion presets.
