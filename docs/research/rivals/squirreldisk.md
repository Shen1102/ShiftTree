# SquirrelDisk 2: design notes (copyleft rival)

Studied: 2026-12-13. Source: official repository `github.com/adileo/squirreldisk`, shallow clone at a commit dated 2026-10-18 (crate version 2.6.1), plus its README and GitHub issues. Not built or run.

**Clean-room note.** SquirrelDisk is AGPL-3.0. This note describes behaviour and design in my own words, so that ShiftTree (MIT OR Apache-2.0) can build features independently. It contains no code, no paraphrase of code, and no file or line references. Terms follow [GLOSSARY.md](../../../GLOSSARY.md).

## Licence

- `AGPL-3.0-only` (in both the manifest and the LICENSE file). AGPL is stricter than GPL, because offering the software over a network also triggers the obligation to share source. Nothing from it may enter ShiftTree.
- v1 (2023) was a Tauri app built on the `pdu` scanner. v2 is a ground-up rewrite by the original author.

## Architecture

- **Native Rust.** The UI is egui/eframe on OpenGL (glow). One binary of about 8 MB for Windows, macOS and Linux.
- A cargo feature removes the GUI. The result is a tiny headless "agent" build, which is uploaded to and run on remote machines over SSH.
- **One process.** No elevation and no MFT path. The whole app runs as the user.
- **Sources:** local disk, SSH (via the agent, using a simple tab-separated line protocol for progress, tree nodes in pre-order, and duplicate-finder requests), and cloud storage through rclone. The app can install rclone itself and manage rclone remotes.
- **Shared tree.** A compact arena tree sits behind a read-write lock. It carries a version counter, bumped on every change, which the UI uses to throw away stale layouts.
- **Extras:**
  - self-update (replaces the executable in place)
  - optional sound effects
  - seven colour themes
  - 25 languages
  - Explorer, Finder and Linux file-manager "Scan with SquirrelDisk" integration
  - portable mode (a `portable` folder next to the executable)
  - a scripted "director" that drives the real UI to record README GIFs
  - a **sponsor banner**: the full ad catalogue is downloaded, and the ad is chosen on the user's machine from coarse signals derived from the scan (OS, language, how full the disk is, up to 8 interest categories). Only aggregate view and click counts are sent, and both personalisation and measurement can be switched off. ShiftTree's "no network, no telemetry" stance is a clear contrast.

## Scan technique

- A worker pool (4 to 8 threads, set by available parallelism, with an environment-variable override) pulls folders from one shared **breadth-first** queue protected by a mutex and condition variable. Breadth-first order is chosen on purpose: the sunburst grows outward from the centre while the scan runs.
- **Per folder:**
  - it lists entries through the standard library's directory reader with one metadata call per entry. On macOS it first tries a bulk-attribute call.
  - it inserts the whole listing into the shared tree under one short write lock, then queues the child folders.
  - a panic while listing one folder is caught, and that folder is marked unreadable, so a bug in one place never hangs the whole Scan.
- **Scan-time pruning** keeps memory bounded:
  - Per folder, only the largest files become nodes: at most 48, and only those at or above a minimum size. That minimum defaults to 32 KiB and scales with the expected data size, from 16 KiB to 1 MiB (about the total divided by four million).
  - All other files of that folder are folded into one "small files" node, shown as an ellipsis and holding their total size and count.
  - The node is **expandable**: opening it re-lists that folder from disk, returning up to 5000 files.
- Never follows symlinks or junctions (they are skipped entirely). It stays on the starting device on Unix, recording other mounts as zero-size "mount" nodes.
- **Live updates.** A file-system watcher (the `notify` crate, so ReadDirectoryChangesW on Windows and FSEvents on macOS) re-lists changed folders and patches the tree. Surviving sub-folders are kept and new ones are scanned. Deleting in Explorer updates the chart within moments.
- **Tree storage.** Each node holds a boxed name, a subtree size (allocated bytes only), a file count, a parent link, first-child and next-sibling links, a kind byte and a flags byte: about 48 bytes plus a heap-allocated name. No timestamps and no logical size are stored. Removed nodes are tombstoned. Because of pruning, the node count grows with the number of folders plus about 48 per folder, not with the number of files.

## Size accounting

The Windows weaknesses are marked **[weak on Windows]**.

- **One size only: allocated.** There is no Logical Size toggle.
- **Windows allocation is estimated.**
  - Cloud placeholders (offline or recall-on-data-access attributes) count as 0.
  - Compressed, sparse or recall-on-open files ask the file system for the compressed size.
  - Every other file is estimated by rounding its length up to 4 KiB and treating files of 700 bytes or less as 0, on the guess that they are resident in the MFT. **[weak on Windows]** This is wrong for Volumes whose clusters are not 4 KiB (exFAT, large-cluster NTFS, ReFS), and only roughly right for resident files.
- **Hardlinks.** On Unix, the first (device, inode) pair to be seen is counted and later names count 0. Across threads that makes it first-seen, so it is not deterministic. **[weak on Windows]** On Windows there is no hardlink identity, so Hardlinked files are counted once per name.
- **APFS clones** are counted once, using a clone id (fixed in 2.5.1 after a 494 GB disk reported 832 GB, #77).
- **ADS:** not counted (the standard library reports only the main stream).
- **Reparse points:** skipped entirely, contributing neither size nor entries.
- **Cloud placeholder folders** (the same attributes on a folder) are not descended into at all. That is safe against hydration, but the files inside disappear from the Tree instead of showing at 0.
- **"Hidden space" pseudo Entry** at the root of a whole-Volume scan: space the Volume reports as used but which is in no scanned file. It is broken into named parts where possible: other APFS volumes in the same container, blocks the file system keeps reserved for root (ext4), and a remainder labelled "Unreadable folders and file system data". There is also a "Free space" slice.

## Visualisation

- **Sunburst (the default).**
  - Rings are fixed-width bands around a central disc, with an adjustable depth.
  - Children are sorted by size. A slice is drawn only if its arc, measured at the middle of the ring, is at least about 4 points long. Inner rings have shorter arcs, so they fold earlier.
  - The tail of smaller siblings becomes one "smaller items" wedge, which can itself be opened as a view showing just that tail.
  - Drawing is capped at about 14,000 segments.
  - The sectors are tessellated into triangles and drawn with a custom shader, with a CPU fallback.
- **Treemap (optional, added in 2.2 after requests for a SpaceSniffer-style view, #50).**
  - Uses the squarified layout from the published algorithm by Bruls, Huizing and van Wijk.
  - A folder shows its own contents, with a header strip, only when its tile is at least about 56 × 44 points.
  - Tiles below about 90 square points fold into a "smaller items" tile, and the smallest of all are dropped.
  - Free space takes its share at the right or bottom edge.
- **Keyed animation.** Every segment or tile has a stable key: the node id, or the parent id plus a flag for "smaller items" groups. When the view changes, each segment smoothly morphs from its old geometry to its new one. Zooming in literally grows the clicked slice into the centre disc or into the whole map, and new tiles grow out of their centres. This is a clean way to animate zoom without special cases.
- **Colours** follow **position in the hierarchy**, not file type. Each top-level child gets a slice of the hue wheel, and its children subdivide that slice, so a whole branch shares a family of hues. A folder frame whose contents are drawn inside it gets a deeper shade. Text is switched between dark and light by tile colour. The v1 complaint that siblings were indistinguishable (#26) was answered in v2 with clearer separators and the hue-follows-parent scheme.
- **Hatching.** Items waiting in the collector are drawn with diagonal hatching.
- **Side list.** Hovering a slice shows its contents in a side list, biggest first.

## Duplicate finding

This is the most carefully designed duplicate finder of the three rivals.

- **Places.** Several "places" (folders, disks, SSH servers, cloud remotes) are listed at once. Files stream into **size buckets** as they are found. Only files that share a size are ever read. File names play no part.
- **Stages:**
  1. **Quick fingerprint:** the first and last 64 KiB, hashed with XXH3-128. Files up to twice that size are read whole, so for them the quick fingerprint is the full one.
  2. **Sampled fingerprint** (the default): the ends plus evenly spread spots, about one per 32 MiB of file and between 16 and 64 spots, for at most about 2 MiB read even from a 100 GB file. Small files are read whole. The design assumes that media files change throughout with any edit or re-encode, so sampling is safe for them in practice.
  3. **Exact mode** (optional): every byte.
- **Cloud matching without downloads.** Cloud remotes report MD5 or SHA-1 for free. When a bucket contains a cloud file, the local files in that bucket are hashed with the same algorithm, so a local photo can match its cloud copy without downloading it.
- **Scheduling.** There is one read queue per disk, server or cloud account. Queues work **biggest possible savings first**, and quick fingerprints before full ones. Big duplicates show up early.
- **Fingerprint cache.** Local fingerprints are remembered between runs, keyed by inode, size and modification time, so comparing again is nearly instant.
- **Excluded folders:** version-control internals, `node_modules`, caches, trash and system bookkeeping (`$RECYCLE.BIN`, System Volume Information). Package bundles (`.app`, `.framework` and so on) are never split.
- **App-managed libraries** (Photos, Lightroom, Final Cut and similar) are listed, so copies elsewhere are found, but files inside them are never offered for removal.
- **Choosing the keeper:**
  - **"Always keep" rules**: case-insensitive whole-path globs, where `**` crosses folders. A copy matching a rule is never marked.
  - When no rule decides, a **preference** applies: oldest, newest or shortest path.
  - Once the user changes a group's selection by hand, the rules stop touching that group.
  - A group in which **every** copy is marked is flagged, so nothing can be left without a copy.
- **Clones.** APFS clones are flagged as "freeing nothing" if removed.
- **Incremental UI updates.** Only size buckets whose groups changed since the last frame are copied to the UI. Copying tens of thousands of groups several times a second had made the screen lag.
- **Safe removal.** Files are removed one group at a time:
  - Before each removal, it checks that the kept copy still exists unchanged in size.
  - The file to be removed must still match the size and modification time seen at comparison time. If it has changed, it is left alone.
  - Two spellings of one path, or a Hardlink to the kept file, are recognised as the kept file itself, and never removed.
  - Removal goes to the Trash when possible. Servers and cloud remotes have no Trash, so it is always permanent there.

## Cleanup and delete UX

- **Collector:** drag slices or list rows into a tray at the bottom. Then move everything to the Trash, delete it permanently, or **copy it to an external drive or a cloud remote first** and then delete. Progress is shown, with a small celebration at the end.
- **Secure erase (optional):** three overwrite passes (zeros, ones, random), each flushed to disk, then a rename to a random name, a truncate and the removal. The UI warns that SSD wear-levelling and copy-on-write file systems make this unreliable, and that full-disk encryption is the real protection. Files with other Hardlinks are only unlinked, never overwritten, because overwriting would destroy the data seen through the other names.
- **Safety rules**, with three verdicts:
  - **Forbidden:** never deleted, whatever the user says.
  - **Caution:** allowed only after an extra confirmation.
  - **OK.**

  These verdicts come from three kinds of list:
  - **Forbidden trees.** The location, everything inside it, and every ancestor are forbidden. Examples: the Windows folder, WindowsApps, System Volume Information, Recovery, Boot, the page, hibernation and swap files, the Recycle Bin, ProgramData\Microsoft, the user's `ntuser.dat`, `.ssh`, keychains.
  - **Forbidden exact.** The location and its ancestors are forbidden, but its contents are allowed with caution. Examples: the drive root, Program Files, ProgramData, Users, the home folder, Documents, Desktop, Downloads, Pictures, AppData and its three sub-folders.
  - **Caution trees.** Their contents need confirmation. Examples: Program Files, ProgramData, AppData.

  Also forbidden: Volume roots, mounted volumes (on Unix), the app's own executable, and dot-folders near the top of home. The rules are **re-checked right before acting**, as the last line of defence.

  **[weak on Windows]** The Windows lists hard-code `C:`. A system installed on another drive letter, a relocated profile or redirected known folders are not covered. ShiftTree should resolve these through the known-folder APIs and environment variables.

## Filters

- Few. The scan root is chosen per scan. A skip list covers OS-specific pseudo-file-systems. "Ignore file" support is still an open request (#39). There are no regex, age or size filters on the main view.

## Export, CLI, settings

- **`squirreldisk <folder>`** opens the app on a folder.
- **`squirreldisk scan <folder>`** prints the biggest items, as a tree (`--depth`, `--top`, with an "… N more" line for the rest) or as JSON. Clever detail: **if the app is already open and holds a finished, watched scan covering that folder, the CLI asks the app and answers from memory instantly**. The answer stays correct because the app keeps that scan current. Otherwise the CLI scans by itself (#76).
- The Windows installer puts the command on PATH.
- **Settings** (a small set): chart style and depth, theme, language, sounds, the folder context-menu integration, watching the file system, and the sponsor preferences.

## Known weaknesses (issue tracker themes)

From the most-commented issues and recent ones, 2026-12-13:

1. **"Missing folders"** (#52, open): the top complaint about the pruning model. By default only items above about 0.1% of the total show, so users think folders are missing. Lesson: **don't drop Entries at scan time**. Aggregating for display is fine, but it must be visibly labelled and expandable.
2. **Wrong totals**: APFS clones counted twice (#77), Docker's sparse disk image shown at its virtual size (#63), and Google Drive streaming folders shown at full size (#24). Each was fixed by better allocated-size accounting.
3. **Colours hard to tell apart** (#26, #64, #45): v1 colours blurred when drilling down. v2 answered with hierarchy-following hues and themes.
4. **Hangs and lock-ups** in v1, mostly on macOS (#15, #19, #42, #60): scans stuck at 100% and the window freezing during scans. v2's rewrite targeted these.
5. **Trust incidents** (#62 "possible malware", #91 "face recognition files", #71 "AI disclosure"): users worry about what a disk tool reads and sends. #91 was a different app's folder whose name happened to be similar. A sponsor-supported app raises the bar for transparency. ShiftTree's local-only stance is a selling point; say so plainly.
6. **Windows specifics**: no MFT and no elevation, so it is slow on huge NTFS Volumes compared with MFT readers. No Hardlink identity. Cluster size is assumed to be 4 KiB. Mount points coinciding with a folder were not handled (#13, open).

## What ShiftTree should take from this (summary)

Treat these as ideas and behaviour to rebuild from these notes, never as code. Ranked in [adopt-copyleft.md](adopt-copyleft.md).

- Keyed morph animation for zoom.
- A labelled, expandable "smaller items" group.
- "Hidden space" broken into named parts.
- Duplicate-finder design: size buckets, quick then sampled or exact fingerprints, biggest-savings-first scheduling per disk, a fingerprint cache, keep rules and preferences, an "every copy marked" guard, and safe removal that re-verifies.
- The three-verdict protected-path model with the ancestor rule and a re-check right before acting, but resolved from known folders rather than hard-coded `C:`.
- A CLI that answers from the running app's live Tree.
- Copy-before-delete as an option in Review.
