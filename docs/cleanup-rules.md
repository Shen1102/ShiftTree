# Cleanup Rules

A Cleanup Rule recognises a kind of reclaimable location and says how safe deleting
it is. ShiftTree's own rules are in `crates/rules/rules/builtin.toml`. Your own go in
`rules.toml` in ShiftTree's data folder, in the same format; a rule with the same `id`
as a built-in one replaces it (set `risk = "dont-touch"` to stop it being suggested
for deleting). A mistake in your file is reported with its line, and the built-in
rules still apply.

```toml
[[rule]]
id      = "rust-target"              # unique; yours replaces a built-in one with this id
name    = "Rust build output"        # shown to you
risk    = "safe"                     # safe | caution | dont-touch
why     = "Built by cargo; the next build makes it again."
kind    = "folder"                   # folder | file; leave out for either
match   = "target"                   # the name; * any characters, ? one; any case
markers = ["../Cargo.toml"]          # optional: must all exist, inside the match or (../) next to it
under   = ["%LOCALAPPDATA%\\pip"]    # optional: the folder the match must be in; ** = any folders
command = "cleanmgr"                 # optional: the tool to use; ShiftTree will not delete it itself
```

Locations may use `%TEMP%`, `%LOCALAPPDATA%`, `%APPDATA%`, `%USERPROFILE%`,
`%PROGRAMDATA%`, `%WINDIR%` and `%SYSTEMDRIVE%`, which follow wherever Windows keeps
those folders. A location starting with `**\` is on any drive, e.g. `**\steamapps`.

How matches are treated:

- Once a folder matches, nothing inside it is suggested again.
- Matching uses only the Scan, never the disk.
- Protected Paths win: a match on a Forbidden path is dropped. A match on a Caution
  path (such as AppData or Program Files) becomes at least Caution, unless the rule
  names its location with `under`: a rule aimed at one place knows it better than the
  general warning. Rules with a `command`, and Don't Touch rules, are never deleted
  by ShiftTree, so Protected Paths do not limit them.
- A Safe match inside a git repository becomes Caution until it is checked that git
  does not track it.
- Matches with nothing on disk (for example cloud-only files) are skipped.

## How the Cleanup tab orders things

Rules are listed biggest first. Within a rule, items untouched longest rank higher
than their size alone would: an item weighs its size × (¼ + ¾ × days since anything
in it changed, up to 90, ÷ 90), so 100 MB changed today ranks below 60 MB nobody has
touched for months. Items under 1 MiB are counted in the totals but not listed.
