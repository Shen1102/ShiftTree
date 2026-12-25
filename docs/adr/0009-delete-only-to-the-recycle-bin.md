# Delete only to the Recycle Bin, one checked item at a time

ShiftTree never deletes anything for good. Deleting moves items to the Recycle Bin with Windows' own file operation (the same as Delete in File Explorer), so every delete can be undone until the Recycle Bin is emptied. We considered offering a permanent delete, which frees space at once and is what several rivals default to, but a disk-space tool is used in a hurry on large folders, and one wrong click there cannot be taken back.

To keep that promise:

- **Each item is checked again just before it goes** (`crates/recycle`): it must still be there, still be the same kind (file or folder), not have become a junction or link, not be in a Forbidden Protected Path when judged on disk, and not have grown by more than 25% *and* 100 MB since the Scan. Otherwise it is skipped and the reason reported.
- **Nothing that is or holds a Cloud Placeholder is deleted**: removing an online-only file frees nothing on this computer and deletes it from the cloud as well.
- **Items are deleted through their real path**, so a `subst` drive letter or a junction on the way cannot point the operation somewhere else, or past the Recycle Bin.
- **The drive's Recycle Bin must be able to take it**, from Windows' own per-drive settings: a fixed drive, its Recycle Bin not turned off, the item no bigger than the bin holds. When this cannot be confirmed, the item is skipped. Windows is also asked to warn rather than delete for good.
- **One item at a time**: a file in use or an item that needs administrator rights fails on its own and the rest continue; cancelling stops before the next item.
- **A duplicate goes only while an identical file stays**: just before each one goes, every byte is compared with a file of its group that isn't being deleted, and that file is held open, so nothing can change or delete it until the copy is in the Recycle Bin. Another name of the same file doesn't count, nor does anything already in the Recycle Bin.

Afterwards the Scan is updated as a fresh Scan without the moved items would be (`Tree::without`), and the report gives each item's outcome, the free space before and after, and what the Recycle Bin now holds, because moving to it frees no space until it is emptied.

## Amendment (2026-12-25): the app only reads, for now

ShiftTree stays a scanner: the app has no command that deletes, moves or changes the user's files. The Cleanup and Duplicates tabs show what takes space and leave acting on it to the user. The engine described here stays in `crates/recycle` with its tests, but the app calls only its free-space query. If deleting comes back, the rules above apply; the ticks and the Review screen are in the history just before this change.
