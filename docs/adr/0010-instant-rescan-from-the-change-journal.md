# Rescans read only what NTFS's change journal says has changed

A Walk Scan of a big drive takes 10 to 80 seconds, and most rescans follow a few changes. NTFS keeps a journal of changes, and Windows lets programs without admin rights read it (`FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`), with the names left out but the file IDs in. So the app notes the journal's position before each Walk Scan, and Rescan then does an **Instant Rescan** (`scan_walk::update`): it lists again only the folders the journal names, walks only folders that are new, moved or had their permissions changed, and carries over the rest. On two real drives: 17 s became 2.2 s (8.4 million items) and 10.5 s became 1.0 s (2.5 million).

- **The result must equal a full Walk Scan.** Tests make random changes (moves, swaps, hardlinks, deletes) and compare everything but folders' "last changed" times. NTFS itself may record a new size in a folder late; a full scan has the same limit.
- **When in doubt, scan in full:** the journal was overwritten or made anew, the folder was replaced, too much changed, any unexpected error. "Scan everything" beside the result forces it.
- **Hardlinks** need file identities to be matched across scans, so Snapshot format version 6 keeps the identity of every file with several names. Older Snapshots still open.
- **It runs in the app, not the Scanner** (an exception to [ADR 0003](0003-scanner-is-a-separate-process.md)): sending millions of Entries both ways would take longer than the work.

- **Files left open:** NTFS notes each kind of change to a file only once until everyone has closed it, so later writes to an open file leave no word. The position therefore also remembers which files were open, and those count as changed.

**After a Fast Scan** the work is split, because that Scan also sees folders only admins can open. The admin Scanner, already running, lists the changed folders and everything in new ones (`scan_walk::collect`; with the backup privilege, so it sees what the Fast Scan saw), and the app works that into its Tree (`scan_walk::update::apply`) without reading any folder itself. Only the changes cross the pipe, under 1 MB in our trials. Three differences:

- A Fast Scan reads the disk itself, where the latest changes may not have arrived yet, so the journal is read from two minutes before it began.
- Sizes of unchanged files are kept from the Fast Scan, and changed files are asked for theirs: both are more exact than the folder listings a Walk Scan has.
- A changed folder that can't be read, or that the Tree does not know, means a full Scan, never a silent gap. So does a Fast Scan that met damaged records.

The journal is small (32 MB by default, 1.5 to 5.5 hours of busy use on the test PC), so this helps rescans of the same day, not of last month. Saved Scans can go on from it too: see [ADR 0012](0012-saved-scans-catch-up.md).
