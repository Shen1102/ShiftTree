<div align="center">

<img src="docs/images/icon.svg" alt="" width="96">

# ShiftTree

**See what is filling your disk.**
A fast disk space analyser for Windows that only looks: it never deletes or changes your files.

[![Checks](https://github.com/Shen1102/ShiftTree/actions/workflows/checks.yml/badge.svg)](https://github.com/Shen1102/ShiftTree/actions/workflows/checks.yml)
![Windows](https://img.shields.io/badge/Windows-x64-0078D4)
![Rust](https://img.shields.io/badge/Rust-1.94%2B-B7410E)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-3DA639)](#license)

[Features](#features) · [Speed](#speed) · [Install](#install) · [Command line](#command-line) · [Development](#development)

<img src="docs/images/tour.gif" alt="Zooming into folders on the treemap, showing only videos, then switching to the sunburst" width="960">

</div>

## Features

- **Two maps of your disk.** A treemap and a sunburst, coloured by file type. Double-click to zoom in; the list beside it follows.
- **Fast on whole drives.** With admin rights ShiftTree reads the NTFS file table directly. Without them, it lists folders in parallel.
- **Instant Rescan.** Later scans read only the folders that changed, using Windows' own change journal. Switch on Live and the results keep themselves up to date.
- **What changed?** After a rescan, see what grew, shrank, appeared or went since the last one, and watch it move on the treemap.
- **Types and age.** Space by file type and by when files were last changed. Click one to see only those files.
- **What could go.** Points out caches, build output, crash dumps and folders that uninstalled apps left behind, and says why each is safe or needs care. You decide what to do with them.
- **Duplicates.** Finds files with the same content, and can compare them byte for byte.
- **Honest numbers.** Counts the space files really take, hardlinks once, and cloud-only files as nothing. Folders it could not read are marked.
- **Export** to CSV or JSON, and a [command-line tool](#command-line).

<table>
  <tr>
    <td width="50%"><img src="docs/images/sunburst.png" alt="The sunburst view"><br><sub><b>Sunburst</b>: folders as rings, up to eight deep</sub></td>
    <td width="50%"><img src="docs/images/age.png" alt="Files not changed for over five years, in colour on the treemap"><br><sub><b>Age</b>: only files last changed over five years ago</sub></td>
  </tr>
  <tr>
    <td><img src="docs/images/cleanup.png" alt="The Cleanup tab showing build output that could be removed"><br><sub><b>Cleanup</b>: what could go, and why</sub></td>
    <td><img src="docs/images/light.png" alt="ShiftTree in light mode"><br><sub><b>Light mode</b>: follows Windows</sub></td>
  </tr>
</table>

<sub>The pictures show the real app with an invented computer's files.</sub>

## Speed

Measured on one PC in December 2026. Yours will differ.

| | Drive with 2.6 million items | Drive with 4.0 million items |
|---|---|---|
| Fast Scan (admin) | 9.3 s | 6.7 s |
| Walk Scan (no admin) | 21.5 s | 11.5 s |

An Instant Rescan of drives with 2.5 and 8.4 million items took 1.0 s and 2.2 s, where a full Walk Scan took 10.5 s and 17 s.

Saved scans stay small: 34 MB for 2.6 million items. ShiftTree keeps the last two of each place, at most 512 MB in all, and saves none that would leave its drive with less than 10 GB free.

## Your files and your privacy

- **Read-only.** The app has no command that deletes, moves or changes your files. It writes only its own saved scans and settings, and exports where you ask.
- **No telemetry.** What a scan finds stays on your PC.
- **Admin rights are optional.** Only a small separate scanner asks for them, not the whole app. Say no and you get a Walk Scan instead.

## Install

Download from [Releases](https://github.com/Shen1102/ShiftTree/releases/latest), for 64-bit Windows:

- **`ShiftTree-<version>-setup.exe`** installs it.
- **`ShiftTree-<version>-no-install.zip`** runs from any folder: unzip it and open `shifttree.exe`. It also holds the [command-line tool](#command-line).

They are not code-signed, so Windows SmartScreen warns the first time: choose "More info", then "Run anyway". `SHA256SUMS.txt` lets you check your download.

Or [build it yourself](#development).

## Command line

`shifttree-cli` lists what is biggest in a folder or drive, or what changed since a saved scan, without admin rights:

```powershell
shifttree-cli D:\Games                                      # what is biggest
shifttree-cli D:\Games --csv games.csv --min-size 10MB      # export it
shifttree-cli D:\Games --save monday.snap                   # keep this scan
shifttree-cli D:\Games --since monday.snap                  # what changed since
```

`--help` shows every option. The exit code is 3 when some folders could not be read. From the source, use `cargo run --release -p shifttree-cli --` in place of `shifttree-cli`.

## Development

You need Windows, Rust 1.94 or later (MSVC), Node 26, pnpm and the Visual Studio C++ build tools.

```powershell
cd app
pnpm install
pnpm tauri dev
```

Run the checks with `cargo test --workspace`, and `pnpm check` and `pnpm test` in `app`. `scripts\package.ps1` builds the installer and the zip into `target\package`.

<details>
<summary><b>What is where</b></summary>

| Path | What |
|---|---|
| `crates/shifttree-core` | Tree model, saved scans, comparisons |
| `crates/scan-ntfs` | Fast Scan (reads the NTFS file table) |
| `crates/scan-walk` | Walk Scan and Instant Rescan |
| `crates/shifttree-scan` | The separate scanner program |
| `crates/treemap` | Layouts of the treemap and the sunburst |
| `crates/rules` | Cleanup Rules and suggestions |
| `crates/dupes` | Duplicate finder |
| `crates/recycle` | Moving files to the Recycle Bin; tested, not used by the app |
| `crates/export` | CSV and JSON export |
| `crates/shifttree-cli` | The command-line tool |
| `app` | The app: Tauri 2 and Svelte 5, with its Rust side in `app/src-tauri` |

`scripts\env.ps1` is for the author's PC, where the tools live on `D:`.

</details>

<details>
<summary><b>Making a release</b></summary>

Set `version` in the root `Cargo.toml`, commit, then push a tag of the same version (`v0.1.0`). GitHub runs every check, builds the installer and the zip, and puts them in a draft release, to be published from the Releases page.

</details>

More: [decisions and their reasons](docs/adr/) · [roadmap](docs/ROADMAP.md) · [writing your own Cleanup Rules](docs/cleanup-rules.md) · [glossary](GLOSSARY.md) · [how other tools compare](docs/research/competitors.md)

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
