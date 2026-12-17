# QDirStat: design notes (copyleft rival)

Studied: 2026-12-13. Source: official repository `github.com/shundhammer/qdirstat`, shallow clone at a commit dated 2026-12-11, plus its `doc/` folder, README and GitHub issues. Not built or run (it is a Qt/Linux app with no native Windows build).

**Clean-room note.** QDirStat is GPL-2.0. This note describes behaviour and design in my own words, so that ShiftTree (MIT OR Apache-2.0) can build features independently. It contains no code, no paraphrase of code, and no file or line references. Terms follow [GLOSSARY.md](../../../GLOSSARY.md).

## Licence

- GPL-2.0 (LICENSE file, and "GPL V2" in every source header). The documentation pages are under the GNU Free Documentation License.
- A Qt rewrite of KDirStat by the same author. A separate KDE4 port is called K4DirStat. The lookalike site qdirstat.com is not affiliated with the project.

## Architecture

- C++ with Qt 5/6 widgets. It targets Linux, BSD and macOS, with no Windows build.
- **Main window:** a tree view (the primary view, with percent bars), a treemap below it, and a details panel on the right. Selection is shared, so clicking in any view selects the item in all of them.
- **Model:** a tree of file-info objects. A folder's direct files are grouped under a `<Files>` pseudo-folder (the "dot entry"), so their total can be compared with each sub-folder at a glance.
- **Attic:** a per-folder `<Ignored>` pseudo-folder holds items that were excluded or filtered out. They are kept and can be browsed, but they add nothing to totals and never appear in the treemap.
- **Package-manager integration** (dpkg, rpm, pacman):
  - **Package view:** shows the disk use of installed packages as a tree.
  - **"Unpackaged files" view:** moves every file owned by an installed package into `<Ignored>`. What is left is exactly the files no package owns, which helps after botched upgrades or manual installs.

## Scan technique

- **Single-threaded, time-sliced.** Folder reads are queued as jobs and processed from a zero-delay timer in the GUI thread. Each tick reads some entries, so the UI stays responsive without any worker threads. The queue also limits how many directory handles are open at once.
- One `lstat` per entry. That gives the device id, which is used to stay on one file system, along with size, allocated blocks, link count, owner and permissions.
- **Mount points** are not crossed by default. They show as mount-point entries that can be read on demand, and there is an option to continue reading at all mount points once (#129). There is a dedicated doc on space hidden *under* a mount point ("shadowed by mount"), which explains why `du`-style totals differ from `df`.
- **Btrfs subvolumes** are handled specially (#39), and a doc explains Btrfs free-space oddities.
- **Cache files.** A scan can be written to, and read back from, a line-oriented text file, gzipped or plain. Each line holds a type, a path or name, size, uid, gid, permissions, mtime in hex, and optional fields such as link count and allocated blocks. Folder lines carry the full path and file lines carry only the name. A Perl script that ships with it writes the same format on headless servers, so a server is scanned with no GUI and viewed on a desktop. Reading cache files was a recurring crash area (#6, #113, #231).
- **Memory.** The maintainer gives a working estimate of **about 300 bytes of RAM per file** (#219: 14 M files used about 4 GB). That is about 10 times ShiftTree's planned flat arrays.

## Size accounting

- **Allocated vs apparent.** Allocated size (blocks) is the default. An "apparent size" counting option was added after #270.
- **Hardlinks: fractional.** A file with *n* links contributes 1/*n* of its size under each of its names. If every name is inside the scanned tree, the shares add up to one copy. If only some names are inside the scan, each folder honestly shows only its share.
  - The failure mode is wrong link counts. On NTFS through ntfs-3g, link counts were unreliable, and folders showed half their real size (#88, 28 comments). QDirStat now distrusts link counts on NTFS and treats such files as single-link, and offers an "ignore hard links" option.
- **Sparse files** come out correct from allocated blocks. Btrfs and CoW sharing (snapshots, reflinks) is not de-duplicated, which is documented as a known source of mismatches.
- Symlinks are shown as entries of their own size and never followed.

## Visualisation

- **Treemap.**
  - Squarified by default, with the older "simple" slice layout as an alternative.
  - **Cushion shading** following van Wijk and van de Wetering, with configurable ambient light (default 40%) and a height scale factor.
  - An optional cushion grid, and an "enforce contrast" option.
- **Colours** come from **MIME categories**: user-configurable categories made of extension and pattern lists, each with a colour. By default documents are blue, images cyan, music yellow, video light green, executables magenta and libraries orange. This is the closest of the three rivals to ShiftTree's file-type breakdown.
- **Folders** are filled with a dark grey gradient, which is what shows through where the children are too small to draw.
- **Tiny items.** Tiles whose larger side would be under a minimum (default 3 px) are not laid out at all. The parent's fill shows instead, so a speckled grey area reads as "many small files here".
- **Interaction:**
  - Click to select (red frame). Ctrl+click to multi-select (yellow frames).
  - The mouse wheel, or Ctrl +/−/0, zooms one level at a time.
  - **Middle-click shows the hierarchy**: it outlines the parent, grandparent and so on in white, and dims everything outside that branch. This answers the most-discussed issue (#176, 63 comments), where users could not see where one folder ends and the next begins.
  - F9 hides the treemap.
- **No sunburst or flame graph.**
- **Statistics windows:**
  - **File type statistics:** totals per MIME category and per extension (#45). "Locate" lists the files of one type.
  - **File age statistics** (F4): files grouped by modification year, with months for this year and last year. Each row shows the file count, percent of files, total size and percent of size. Inactive years are shown as empty rows, so gaps stand out. The window follows the main selection ("sync with main window"). "Locate" lists up to 1000 files of a year or month. It was inspired by an admin's request for archiving old data (#165).
  - **File size statistics:** a histogram over buckets with **percentile-clipped ranges**. It shows P*a*..P*b* instead of min..max so a few huge outliers do not flatten the chart, and an overflow panel summarises what was cut off. It also shows percentile tables.
  - **Filesystems window:** mounted file systems with their sizes and free space.
  - **Unreadable folders window:** a list of every folder that could not be read (permission denied), so the user knows the totals are incomplete.

## Duplicate finding

- None. QDirStat finds Hardlinks but does not compare content.

## Cleanup and delete UX

- **Cleanup actions** are user-configurable **command templates**. Each action has:
  - a title, and a command line with placeholders for the full path, the name and the containing folder, plus pseudo-commands for "the user's terminal" and "the user's file manager"
  - which item kinds it applies to: folders, files, or `<Files>` pseudo-folders
  - whether to recurse
  - whether to ask for confirmation
  - which shell to use
  - a **refresh policy**: no refresh, refresh this item, refresh the parent, or "assume deleted", which removes the item from the Tree without rescanning
  - an **output-window policy**: always show, show if slow (with a timeout), or show on error; plus auto-close
- **Built-in actions:**
  - Move to Trash, and delete immediately
  - open a file manager or terminal here
  - check the file type
  - compress
  - `make clean` and `git clean`
  - delete junk files
- Actions whose command looks destructive are flagged.
- **Dangerous-selection warning:** a dialog appears before running actions on system areas (files owned by system users or under system paths).
- A dedicated Refresher re-reads the affected parts afterwards.
- **Keyboard caution:** a macOS bug where the Delete shortcut fired while typing in a file dialog (#320) is a reminder to scope destructive shortcuts to the views.

## Filters

- **Exclude rules**, each with:
  - a pattern (regex, wildcard or fixed string; case-sensitive or not)
  - a choice to match the **full path** or **just the name**
  - optionally, **"match any direct file child"**: exclude a folder *because it contains* a marker file such as `.nobackup`
- Excluded folders go into `<Ignored>` and still show there.
- Requests led to "exclude from the context menu" (#69) and "filter or hide file types in the treemap" (#92).
- Find Files: by name or pattern, type and size.

## Export, CLI, settings

- **Cache files** are the export, re-open and server-scan format. Exporting statistics as CSV, image or PDF was requested (#182).
- **CLI:** open a path or a cache file. There is no headless report mode in the app itself; the Perl writer fills that role.
- **Settings:**
  - per-window layouts
  - MIME categories
  - exclude rules
  - cleanup actions
  - treemap colours and shading
  - column layouts
  - bookmarks

## Known weaknesses (issue tracker themes)

From the most-commented issues, 2026-12-13:

1. **Treemap navigation** (#176, 63 comments, and #73): users found it hard to see folder boundaries and wanted hover outlines and file info on the map. The maintainer resisted and offered the middle-click hierarchy view. There is clear demand for **"highlight the parent folder on hover"**.
2. **Hardlinks on NTFS** (#88, #124): the fractional model showed folders at half size whenever link counts were wrong, or when the other names were outside the scan.
3. **Memory** (#219): about 300 B per file, so 9 GB on a 28 TB array and the scan never finished. The model is heavy.
4. **Crashes reading cache files** (#6, #113, #231): untrusted files should be parsed defensively. This applies directly to ShiftTree's Snapshot loader ([ADR 0006](../../adr/0006-snapshots-are-zstd-binary-files-not-sqlite.md)).
5. **Requests turned down or worked around:**
   - real-time change flashes like SpaceSniffer (#183)
   - **comparing two snapshots** (#139): the maintainer's workaround is to keep one old window open next to a new scan. Together with WinDirStat #104, this shows lasting demand for ShiftTree's Comparison.
6. **No Windows build** and a single-threaded scan, so it is slow on large file counts.

## What ShiftTree should take from this (summary)

Treat these as ideas and behaviour to rebuild from these notes, never as code. Ranked in [adopt-copyleft.md](adopt-copyleft.md).

- The hierarchy highlight: outline ancestors and dim the rest.
- A `<Files>` grouping option in the tree list.
- An `<Ignored>` view for excluded Entries, so exclusions are visible.
- Exclude rules that can match a marker file inside a folder (for example `CACHEDIR.TAG` or `.nobackup`).
- File-age and size-distribution statistics with percentile clipping, synced to the selection.
- An unreadable-folders list.
- Cleanup-action templates with refresh policies.
- The "unpackaged files" idea, reworked for Windows as leftovers of uninstalled apps.
- The fractional-Hardlink model, as a lesson in what *not* to depend on.
