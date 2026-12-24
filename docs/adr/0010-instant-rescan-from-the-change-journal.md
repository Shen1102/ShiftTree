# Rescans of a Walk Scan read only what NTFS's change journal says has changed

A Walk Scan of a big drive takes 10 to 80 seconds, and most rescans follow a few changes. NTFS keeps a journal of changes, and Windows lets programs without admin rights read it (`FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`), with the names left out but the file IDs in. So the app notes the journal's position before each Walk Scan, and Rescan then does an **Instant Rescan** (`scan_walk::update`): it lists again only the folders the journal names, walks only folders that are new, moved or had their permissions changed, and carries over the rest. On two real drives: 17 s became 2.2 s (8.4 million items) and 10.5 s became 1.0 s (2.5 million).

- **The result must equal a full Walk Scan.** Tests make random changes (moves, swaps, hardlinks, deletes) and compare everything but folders' "last changed" times. NTFS itself may record a new size in a folder late; a full scan has the same limit.
- **When in doubt, scan in full:** the journal was overwritten or made anew, the folder was replaced, too much changed, any unexpected error. "Scan everything" beside the result forces it.
- **Hardlinks** need file identities to be matched across scans, so Snapshot format version 6 keeps the identity of every file with several names. Older Snapshots still open.
- **It runs in the app, not the Scanner** (an exception to [ADR 0003](0003-scanner-is-a-separate-process.md)): sending millions of Entries both ways would take longer than the work.

Not covered: a Fast Scan is still repeated in full, because it also sees folders that only admins can open, whose changes can't be followed without those rights. Saved Scans opened later are not updated either: the journal is small (32 MB by default, 1.5 to 5.5 hours of busy use on the test PC).
