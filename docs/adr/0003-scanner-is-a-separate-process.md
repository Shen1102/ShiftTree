# The Scanner is a separate process; only it is elevated

Fast Scans need admin rights. Instead of relaunching the whole app elevated, a small `shifttree-scan.exe` is launched (elevated when needed) and streams the Tree to the never-elevated app over a named pipe. This avoids elevated-WebView2 problems (e.g. drag-and-drop disabled), and a Scanner crash cannot take down the UI.

## Amendment (2026-12-13): how it is built

- **Every** Scan runs in the Scanner, Walk Scans included, so no Scan can crash the window. One Scanner per Scan; it exits after sending the result. Only a Fast Scan asks for admin rights (UAC).
- **Pipe:** the app creates two one-way pipes (`<name>-events`, `<name>-commands`) so it can send Cancel while waiting for events. The name has 128 random bits; the app must be the first instance (nobody can create it first); only the current user may open it, from this machine only; one connection only, and it must come from the process the app started, or it is refused.
- **Messages** (`shifttree-scan::protocol`): length-prefixed frames with a size limit per kind, checked before anything is allocated. The Scanner obeys only *Scan* and *Cancel*. The finished Tree travels in Snapshot format, whose reader validates it, so a broken Scanner cannot hand the app a broken Tree.
- **Failure:** if the pipe closes before the result, the app reports "The scanner stopped unexpectedly" and keeps the last good Scan. Cancel asks first and closes the Scanner by force after 2 s. The Scanner also stops by itself if the app goes away.
- **Cost:** handing over a 4-million-Entry Tree takes about 1.5 s (Snapshot write ≈ 0.8 s, read ≈ 0.5 s), which is why Snapshot format v3 stores each folder's child order instead of re-sorting on load.

## Amendment (2026-12-13): the admin Scanner lives for the app session

A Scanner now serves one Scan after another until the app closes the pipe. The admin Scanner for Fast Scans is started on the first Fast Scan and kept until the app exits, so UAC asks once per app launch. If the user declines, the app does not ask again until it is restarted. Walk Scans still get a fresh non-admin Scanner each time. The `Done` message also carries the number of damaged MFT records (protocol version 2).

Protocol version 3 adds the live preview. A Scan request carries `preview_ms`; when it is above 0, a Walk Scan sends a `Preview` message that often (the app asks for 1000 ms), and once more with the final totals when the walk ends. A preview holds up to 128 top-level folders by size, one row for files directly in the scanned folder, and one "Other" row for the rest; readers refuse more than 130 rows. Each row is marked done once every folder under it has been listed. `Progress` also carries `total`, what `entries` counts up to: the number of MFT records for a Fast Scan, 0 for a Walk Scan. Fast Scans send no preview, since nothing is known per folder until the file table has been read.
