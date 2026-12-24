# ShiftTree

A fast, Windows-first disk space analyzer: see what is using space, what changed since last time, and what is safe to remove.

- Terms: [GLOSSARY.md](GLOSSARY.md)
- Decisions: [docs/adr](docs/adr/)
- Scope: [docs/ROADMAP.md](docs/ROADMAP.md)
- Market research: [docs/research/competitors.md](docs/research/competitors.md)

## Layout

| Path | What |
|---|---|
| `crates/shifttree-core` | Tree model, Snapshots, Comparisons |
| `crates/scan-ntfs` | Fast Scan (reads `$MFT`) |
| `crates/scan-walk` | Walk Scan (parallel, no admin) |
| `crates/rules` | Cleanup Rules and Suggestions |
| `crates/shifttree-scan` | The Scanner executable |
| `crates/export` | CSV and JSON export |
| `crates/shifttree-cli` | The command-line tool |
| `app/` | Tauri 2 + Svelte 5 UI (`app/src-tauri` is the Rust side) |

## Develop

Requires Rust 1.94 or later (MSVC), Node 26, pnpm and the VS C++ build tools. `scripts/env.ps1` puts the project toolchain on PATH for the current shell.

```powershell
. .\scripts\env.ps1
cd app; pnpm install; pnpm tauri dev
```

## Release

`scripts/package.ps1` builds the installer and a zip that needs no installing into `target\package`. To release, set `version` in the root `Cargo.toml`, commit, then push a tag of the same version (`v0.1.0`). GitHub runs every check, builds both and puts them in a draft release; publish it from the Releases page.

The files are not code-signed, so Windows SmartScreen warns the first time one is run.

## Command line

`shifttree-cli` lists what is biggest in a folder or drive, or what changed since a saved scan, and exports it, without admin rights:

```powershell
cargo run --release -p shifttree-cli -- D:\Games --csv games.csv --min-size 10MB
cargo run --release -p shifttree-cli -- D:\Games --save monday.snap
cargo run --release -p shifttree-cli -- D:\Games --since monday.snap
```

`--help` shows every option. It ends with 3 when some folders could not be read.

## License

MIT OR Apache-2.0, at your option.
