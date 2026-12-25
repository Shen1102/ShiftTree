# Roadmap

See [GLOSSARY.md](../GLOSSARY.md) for terms and [docs/adr](adr/) for decisions.

## Next: "fix now" phase
From [research/feature-adoption.md](research/feature-adoption.md) Phase 0: long paths, lower-memory TreeBuilder, FileId validity, WOF sizes, seek-penalty-aware threads, exact UTF-16 names. Done. The Scanner process is in place (every Scan runs in `shifttree-scan.exe`). Fast Scan is built (whole NTFS drives, via the admin Scanner kept for the app session, with a Walk Scan fallback); still to do are its admin-only parity run (`scripts/fast-scan-check.ps1`) and the live UAC check. The live preview while scanning is built: a Walk Scan shows the largest top-level folders filling in (✓ when finished), and a Fast Scan shows how much of the file table has been read. Incomplete Scans are marked (Unreadable and Incomplete Folders, ⚠ in the list, reasons for each unreadable folder), and whole-drive Scans show `<Unknown>` space so totals match Windows' used space. The treemap is built (Phase 2 first round: squarified and cushion-shaded, colours by file type, "smaller items" tiles, parent-folder highlight on hover, click to select, double-click to zoom, shared zoom with the list). The Types panel is built: space by File Type and extension for the current folder, and clicking one filters the treemap (others turn grey) and the list (the largest 1,000 matching files). The treemap has four shading styles (Classic, Flat, Soft, High contrast) and two palettes (Standard, evened out to one OKLab lightness; Colour-blind safe), chosen from its ⋯ menu. Zooming and the size switch animate (250 ms): tiles are matched by id and slide from where they were, hidden ones grow out of their folder or "smaller items" tile, and the old view leaves with the camera; an Animate switch in the ⋯ menu and Windows' reduced-motion setting turn it off. Hatched reclaimable tiles and animating deletes and rescans wait for Phase 3. Phase 3 has started: the Snapshot loader is fuzzed (20,000 damaged files on every test run, a 2-million-file run on demand) and now refuses files with children, folders smaller than their contents, and bodies far larger than their compressed size. Protected Paths decide what a future delete may touch: Forbidden, Caution or Allowed, from the folders Windows reports (moved Documents folders included), however the path is spelled and wherever junctions and short names lead. Cleanup Rules are in place (TOML, built-in and your own, see [cleanup-rules.md](cleanup-rules.md)) and turn a Scan into Suggestions in milliseconds, with a curated list of 37 Windows, browser, developer-tool and app locations. The side panel has a Cleanup tab beside Types: what can be freed (Safe, Caution, and via Windows' own tools), each rule biggest first with its reason and items, a Copy button for tool commands; clicking a rule shows only its items in the treemap and list, clicking an item selects it. The delete engine is built (`crates/recycle`, ADR 0009): each item is checked again, then moved to the Recycle Bin through its real path, only where the drive's Recycle Bin can take it, one at a time; the Scan then updates itself. Rules and items are ticked in the Cleanup tab and moved from the Review screen, which lists exactly what will go, asks for a second tick for Caution items, shows progress with Stop, and ends with what was skipped and why. The installer (`scripts/package.ps1`) puts `shifttree-scan.exe` next to the app, in Program Files: it can run as admin, so other programs must not be able to replace it.

## v1
- Fast Scan (NTFS `$MFT`, elevated Scanner) and Walk Scan (parallel, no admin)
- Treemap (WebGL2, cushion shading, animated zoom) + tree list
- File-type breakdown with click-to-filter
- Snapshots (local, Retention 10/Volume, 2 GB, pinning) and Comparisons
- Cleanup Rules (curated TOML + user rules) and Suggestions
- Safe delete: Recycle Bin by default, Review screen, protected system paths
- Windows 11 Fluent look, dark + light, design tokens for later restyles

## v1.x
- ◐ Duplicate finder by content (size → partial hash → full hash), hardlink-aware: finding, checking and deleting copies done; replacing copies with hardlinks still to do
- ✅ Instant Rescan from the USN journal: Rescan reads only the folders that changed, after a Walk Scan or a Fast Scan ([ADR 0010](adr/0010-instant-rescan-from-the-change-journal.md)). A saved scan that is opened is brought up to date the same way, if the journal still reaches back that far ([ADR 0012](adr/0012-saved-scans-catch-up.md)). With Live on, the results update by themselves while the window is open ([ADR 0011](adr/0011-live-update-in-two-steps.md))
- ✅ Sunburst view: chosen in the ⋯ menu instead of the treemap; up to 8 rings, folders coloured by the File Type that fills most of them, names along the arcs, animated opening, a click on the centre goes up
- ✅ Age tab: space in the current folder by when its files were last changed; a click on a band filters the map and the list to it
- ✅ Leftovers of uninstalled programs in the Cleanup tab: folders no installed program seems to own and nothing changed for six months; a guess, so Caution and ticked one by one
- ✅ CSV / JSON export (Export… in the app for the folder in view, items of 1 MB and up) and `shifttree-cli` (Walk Scans; lists the biggest items, exports everything or from a size up; keeps scans with `--save` and lists what changed since one with `--since`; exit code 3 when some folders could not be read)
- ✅ Animated Comparison: "Show on the map" beside "Since the scan …" shows the folder in view as the last saved scan had it, then moves the tiles to how it is now (treemap only)
- ◐ Other drives: network shares are read with 16 threads, file systems and servers that don't know the best way to list a folder still get exact sizes, and a mapped drive no longer shows the rest of the server's disk as Unknown. exFAT, FAT32 and ReFS are tested on virtual disks by the GitHub check; still to try on a real NAS
- ✅ Releases built by GitHub Actions: every push runs all checks; a version tag builds the installer and a no-install zip into a draft GitHub Release. Not code-signed yet

## Quality bar
- Fast Scan and Walk Scan totals must match on the same folder
- MFT parser fuzzed with `cargo-fuzz`; no `unwrap()` in the scan path
- Local crash log only, no telemetry
- Test-first
