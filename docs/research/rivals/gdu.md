# gdu (Daniel Milde)

- **Repo:** https://github.com/dundee/gdu, shallow clone at `D:\dev\research\gdu`, commit `0ae1a90` (2026-12-12). Module `github.com/dundee/gdu/v6`, Go 1.26. Benchmarked release: v6.0.0.
- **Licence:** MIT, confirmed from `LICENSE.md`: "Copyright 2020-2021 Daniel Milde".
- **Attribution if we port ideas or code:** gdu is Go, so anything we take is a port, not a copy. If logic is closely ported, add `Portions derived from gdu, copyright (c) 2020-2021 Daniel Milde, MIT License (https://github.com/dundee/gdu)` to the file header and `THIRD-PARTY-NOTICES`.

## Architecture

- `pkg/analyze`: the scan engine. A parallel or sequential walker (`walk.go`) feeds a pluggable "sink": an in-memory tree (`parallel.go`), SQLite (`sqlite_*.go`) or BadgerDB (`badger/`) storage for trees larger than RAM, or an archive browser (`zipdir.go`, `tardir.go`). Per-OS directory readers live in `dir_reader_*.go`, with Windows specifics in `dir_windows.go`.
- `internal/tui` (tview), `internal/webui` (embedded web UI: `--web`, an action token for deletes, reveal in Explorer), `internal/cleanup` (classification), `internal/report` (ncdu-compatible JSON export and import), `internal/remove` (deleter), `internal/selfupdate`.

## Scan technique (Walk only)

- **Parallelism:** a bounded semaphore of `2 × GOMAXPROCS` slots. A subdirectory is walked in a new goroutine when a slot is free, and **inline in the current goroutine otherwise, so it never blocks waiting** (`pkg/analyze/walk.go:50-60, 80-90`). Each `walkNode` has an atomic `pending` count, and whichever goroutine finishes last closes the folder. `--sequential` is the HDD mode. `--max-cores` is capped at 8.
- **Windows listing:** `os.ReadDir` (`dir_reader_other.go:21-28`). Go's Windows `ReadDir` batches `FindFirstFile`-style records, so `DirEntry.Info()` normally costs no extra syscall.
- **Size on Windows** (`pkg/analyze/dir_windows.go`):
  - `Usage = info.Size()`, the **Logical Size**. The comment says "No block info on Windows, use apparent size". There is no cluster rounding.
  - Only for `FILE_ATTRIBUTE_COMPRESSED | SPARSE_FILE` does it call `GetCompressedFileSizeW` on the path: one extra syscall, for those files only.
  - `RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS` files count 0.
  - **Hardlinks are not identified on Windows** ("Hard links are not identified on Windows"), so every name is counted.
  - Directories' own size is 0.
- **Tree:** a pointer-based `File { Parent fs.Item (iface 16 B), Name string (16 B + data), Size, Usage, Mli int64, mtime (12 B), Flag rune, extra *fileExtra }`. That is about 80 B plus the name, plus a 16 B interface slot in the parent's `Files` slice, plus Go GC overhead: roughly **120–150 B per Entry in practice**. The SQLite and Badger sinks trade speed for bounded RAM.

## Size accounting summary (Windows)

| Case | gdu |
|---|---|
| "Disk usage" | = Logical Size (wrong for small files: no cluster rounding; resident files show their length) |
| Compressed / sparse | real allocation through `GetCompressedFileSizeW` |
| Hardlinks | **counted per name** (overcount) |
| ADS | not counted |
| Cloud placeholders | 0 |
| Reparse points | symlinks not followed (`-L` follows file symlinks only); junctions are listed as links |

## UI ideas and standout features

- **Cleanup classifier** (`internal/cleanup`): categories (build-artifact, package-cache, app-cache, toolchain, ml-model, installer, git-ignored), each with a **Confidence** of `safe` or `review`. Rules are **user-extensible YAML** in `~/.gdu.yaml` with `dir`/`file`/`path`/`under` matchers and **`markers`**: sibling files that must exist, such as `package.json` or `pyproject.toml` (`rules.go:34-80, 135-150`). An exclude list protects paths. It never deletes anything. This maps almost one-to-one onto our Cleanup Rule + Risk Level.
- **Web UI** (`--web`): donut, table and treemap in a browser, served on localhost with a random port. Deletes require an action token (`webui/action_token.go`).
- **Storage back ends:** `--db x.sqlite|x.badger` stores the analysis, and `-r` re-reads it without rescanning.
- **Archive browsing:** zip, jar and tar(.gz/.bz2/.xz) treated as folders, with a budget limit.
- **Time filters:** `--max-age`, `--min-age`, `--since`, `--until`. Also type filters, `--top N`, ncdu JSON `-o` and `-f`, `--collapse-path` for single-child chains, and `--exclusive-size` (reflink/APFS-aware, Linux and macOS only).
- `--self-update`, `--no-delete`, `--no-spawn-shell` and `--no-view-file` for locked-down use.

## Weaknesses (on Windows)

- Its "disk usage" is not Size on Disk. Hardlinks are counted twice and ADS ignored, so its totals are not comparable with Size on Disk totals such as ours.
- No MFT path, and pointer-heavy Go structures with GC pauses on multi-million-entry trees.
- `--max-cores` is capped at 8.

## What to port (ideas, not code)

| What | Where | Use in ShiftTree |
|---|---|---|
| Cleanup rule schema with `markers`, `under`, `confidence`, user overrides and an exclude list | `internal/cleanup/rules.go:34-150`, `classify.go` | `crates/rules` TOML schema (add `markers` and `under`) |
| "Spawn a goroutine when a slot is free, else recurse inline" (never block) | `pkg/analyze/walk.go:50-140` | sanity check for `scan-walk`'s rayon-scope approach; nothing to change |
| Compressed/sparse fix via `GetCompressedFileSizeW` | `pkg/analyze/dir_windows.go` | not needed: `FileIdExtdDirectoryInfo.AllocationSize` already gives it |
| Archive-as-folder browsing | `pkg/analyze/zipdir.go`, `tardir.go` | v1.x idea |
| ncdu JSON import/export | `internal/report` | v1.x CLI export |
