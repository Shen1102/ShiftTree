# An opened saved Scan is brought up to date from the change journal, or left as it is

A saved Scan opens at once but shows the past. NTFS's change journal outlives ShiftTree and restarts of Windows, so if it still holds everything since the Scan, reading only the changed folders ([ADR 0010](0010-instant-rescan-from-the-change-journal.md)) is enough. So each Scan is saved with where the journal stood, and opening it shows the saved results first, then swaps in the new ones the way Live Update does ([ADR 0011](0011-live-update-in-two-steps.md)).

- **Only the light way.** It never asks for admin rights and never starts a full Scan. If the journal no longer reaches back, too much changed, or the Scan was a Fast Scan and no admin Scanner is running, the saved results stay and say from when they are. Rescan after a Fast Scan then asks for admin rights once and still reads only what changed.
- **Beside the Snapshot, not in it.** The position is of use for the newest Snapshot of a Volume only, and Snapshots are kept for months. It is one small file per Volume (`<volume>.note`) with a checksum, which names the Snapshot it belongs to; if anything about it is off, it counts as missing.
- **Not saved again.** As with Live Update, only Scans and Rescans become Snapshots.
