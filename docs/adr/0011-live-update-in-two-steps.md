# Live Update makes new results beside the old ones, and swaps them in when the page is ready

With **Live** on, the results on screen follow the drive: every ten seconds or more the app does an Instant Rescan ([ADR 0010](0010-instant-rescan-from-the-change-journal.md)) and shows what it finds. The danger is ids: every Tree numbers its Entries anew, so an id the page still holds would mean another file. For a delete that would be a disaster. So:

- **Two steps.** `look` makes the new Tree beside the current one. `show` swaps it in and tells the page the new ids of the folder in view, the selection and the open folders (found by path). In between, the page may decide it isn't a good time.
- **Every Tree has a version.** Whatever reviews or deletes sends the version its ids are from, and is refused if the Tree has been replaced since. This holds even if the page gets something wrong.
- **It waits** while anything is ticked, the Review screen is open, a delete or duplicate search runs, or the window is minimised.
- **Never by surprise.** It never asks for admin rights and never starts a full Scan. If a Fast Scan's admin Scanner is gone, or the changes can't be followed three times in a row, it stops and says so.
- **Light.** It uses a quarter of the processors, and waits twenty times as long as the last look took (10 seconds to 5 minutes). If the folders it read say what the Tree says already, no new Tree is made.
- **Not saved.** Only Scans and Rescans become Snapshots; otherwise updates would push out the older ones.

It is off until switched on, and the choice is remembered.
