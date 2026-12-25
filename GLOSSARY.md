# ShiftTree

ShiftTree is a Windows-first disk space analyzer: it shows what is using space on a drive, how that changed over time, and what can safely be removed.

## Scanning

**Volume**:
A mounted drive or share that ShiftTree can scan, such as `C:` or `\\nas\media`.
_Avoid_: Disk, partition

**Scan**:
One pass over a Volume (or a folder within it) that produces a Tree.
_Avoid_: Index, crawl

**Fast Scan**:
A Scan that reads the NTFS Master File Table directly; requires admin rights and an NTFS Volume.
_Avoid_: MFT mode, admin scan

**Instant Rescan**:
A rescan that reads only the folders that changed since the last Scan; the result is the same as scanning everything again.
_Avoid_: refresh, incremental scan

**Live Update**:
An Instant Rescan that the app does by itself while results are on screen, if switched on.
_Avoid_: watching, auto-refresh, real-time

**Walk Scan**:
A Scan that enumerates folders through the normal file APIs; works without admin and on any file system.
_Avoid_: Slow scan, fallback scan

**Scanner**:
The separate program that performs Scans and streams the resulting Tree to the app.
_Avoid_: Worker, service, daemon

## The model

**Tree**:
The complete hierarchy of Entries found by one Scan, with sizes rolled up to every folder.
_Avoid_: Index, dataset

**Entry**:
A single file or folder in a Tree.
_Avoid_: Node, item, record

**Size on Disk**:
The space an Entry actually occupies on the Volume, after compression, sparseness and cluster rounding; the default size shown.
_Avoid_: Allocated size, physical size

**Logical Size**:
The length of a file's contents as reported by the file system, regardless of how it is stored.
_Avoid_: Apparent size, file size

**Duplicates**:
Separate files with the same content. They are **Probable** when their size and a fingerprint of their start, middle and end match, and **Same** once every byte has been compared. Hardlinks are one file, so never Duplicates of each other.
_Avoid_: Clones

**Keep Rule**:
Which one of a set of Duplicates stays (outside Downloads, oldest, newest or shortest path) when the others are ticked for a Safe Delete. It never ticks one that a project, package or program may need where it is.
_Avoid_: Preference, filter

**Hardlink**:
One of several names for the same file. The file's size is credited once, to its alphabetically first path within the Scan; the other names are shown but add nothing to their folders.
_Avoid_: Link, alias, duplicate

**Orphaned Entry**:
An Entry whose parent folder no longer exists on the Volume; it is placed under a virtual `<Orphaned files>` folder at the top of the Tree so totals still add up.
_Avoid_: Lost file, dangling entry

**Unreadable Folder**:
A folder whose contents could not be listed (e.g. access denied); it is shown with nothing in it and marked ⚠.
_Avoid_: Skipped folder, locked folder

**Incomplete Folder**:
A folder whose true size may be larger than shown: it is Unreadable, contains an Unreadable Folder, or (for the whole Volume) the Scan met damaged records it could not place.
_Avoid_: Partial folder, broken folder

**Unknown Space**:
Used space on a Volume that a Scan of the whole Volume could not attribute to any Entry (file-system metadata, Unreadable Folders, files that changed during the Scan); shown as one `<Unknown>` Entry so the total matches what Windows reports. It has Size on Disk only.
_Avoid_: Missing space, system space

**Cloud Placeholder**:
A file whose contents live in a cloud service (e.g. OneDrive) and are not on the Volume; counts as zero Size on Disk.
_Avoid_: Online-only file, stub

## Views

**Treemap**:
A map of the current folder in which every file is a rectangle whose area is its size, nested inside its folders and coloured by file type.
_Avoid_: Block view, heat map

**Sunburst**:
The other map of the current folder: the folder is the centre, each level below it a ring, and every item an arc whose length is its size; folders take the colour of the File Type that fills most of them.
_Avoid_: Pie chart, ring chart, radial map

**Smaller Items Tile**:
One treemap rectangle (or Sunburst arc) standing for the children of a folder that are each too small to draw; it keeps the folder's proportions exact.
_Avoid_: Other, misc tile

**File Type**:
One of the groups files are coloured and counted by (Video, Programs, Game Assets, …), decided by the file's extension.
_Avoid_: Category, kind, format

**Age**:
How long ago a file was last changed, as Windows records it; not when it was put on this PC or last opened. The Age tab adds up the current folder's space in bands of it, and a band can be picked like a **Type Filter**.

**Type Filter**:
A File Type, or one extension within it, picked in the Types panel: the treemap shows only matching files in colour and the list shows only the largest matching files.
_Avoid_: Search, highlight

## History

**Snapshot**:
A saved, timestamped Tree for one Volume, stored locally so later Scans can be compared against it. Not an app version.
_Avoid_: Backup, save, release

**Pinned Snapshot**:
A Snapshot the user has marked to be kept forever, exempt from Retention.
_Avoid_: Locked, starred

**Data Folder**:
Where ShiftTree keeps saved Snapshots, remembered file fingerprints and the user's own Cleanup Rules; chosen by the user, and never filled past what the drive can spare.
_Avoid_: app data, profile folder

**Retention**:
The rule that decides which Snapshots are deleted automatically (oldest first, beyond 2 per Volume or 512 MB total).
_Avoid_: Cleanup, pruning

**Comparison**:
The per-Entry size differences between two Snapshots of the same Volume.
_Avoid_: Diff, delta report

## Cleanup

**Cleanup Rule**:
A named pattern that recognises a kind of location (e.g. browser cache, `node_modules`) and states its Risk Level and why.
_Avoid_: Filter, heuristic

**Protected Path**:
A location ShiftTree never deletes (Forbidden), or deletes only after a warning (Caution): Windows itself, drive roots, profile folders, installed programs, ShiftTree's own folders. A folder that contains a Forbidden one is Forbidden too.
_Avoid_: system path, blacklist

**Marker**:
A file whose presence confirms what a location is, e.g. `Cargo.toml` next to a `target` folder, or `CACHEDIR.TAG` inside a cache.
_Avoid_: signature, hint

**Risk Level**:
How safe it is to delete what a Cleanup Rule matches: Safe, Caution, or Don't Touch.
_Avoid_: Severity, safety score

**Suggestion**:
An Entry matched by a Cleanup Rule, shown to the user as reclaimable space in the Cleanup tab.
_Avoid_: Recommendation, finding

**Safe Delete**:
Moving the items the user confirmed to the Recycle Bin, each checked again just before it goes; never a permanent delete. Not in the app for now: ShiftTree only reads (ADR 0009).
_Avoid_: purge, wipe, erase

**Review**:
The screen where the user confirms the exact Entries and total space before anything is deleted.
_Avoid_: Confirm dialog, cart

## Distribution

**Release**:
A built, installable version of the ShiftTree app published to GitHub Releases.
_Avoid_: Snapshot, build, version (when meaning the installer)
