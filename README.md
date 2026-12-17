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
| `app/` | Tauri 2 + Svelte 5 UI (`app/src-tauri` is the Rust side) |

## Develop

Requires Rust (stable, MSVC), Node 26, pnpm and the VS C++ build tools. `scripts/env.ps1` puts the project toolchain on PATH for the current shell.

```powershell
. .\scripts\env.ps1
cd app; pnpm install; pnpm tauri dev
```

## License

MIT OR Apache-2.0, at your option.
