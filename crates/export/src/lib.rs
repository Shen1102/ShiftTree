//! Writes a Scan, or one folder of it, as CSV (for spreadsheets) or JSON (for
//! programs): one line or object per item, a folder before what is in it, biggest first.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use shifttree_core::{EntryId, EntryKind, ORPHANS, SizeKind, Tree, UNKNOWN};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Csv,
    Json,
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub format: Format,
    /// Items smaller than this both on disk and in Logical Size are left out. Their
    /// folders still count them.
    pub min_size: u64,
    pub folders_only: bool,
    /// When the Scan was made (Unix seconds), if known; only JSON says it.
    pub scanned_at: Option<u64>,
}

/// How many items were written, and how many were left out for being small (or files).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Written {
    pub items: u64,
    pub left_out: u64,
}

/// Writes `from` and everything in it. `from` itself is always written.
pub fn write(
    tree: &Tree,
    from: EntryId,
    opts: &Options,
    out: &mut impl Write,
) -> io::Result<Written> {
    let mut done = Written::default();
    match opts.format {
        // The mark at the start is how Excel knows the file is UTF-8.
        Format::Csv => out.write_all(
            "\u{FEFF}Path,Type,Size on disk (bytes),Logical size (bytes),Files,Modified (UTC),Notes\r\n"
                .as_bytes(),
        )?,
        Format::Json => {
            write!(out, "{{\"path\":")?;
            json(out, &tree.path(from))?;
            write!(out, ",\"scannedAt\":")?;
            json(out, &opts.scanned_at.map(|t| iso(t, 'T', "Z")))?;
            write!(out, ",\"minSize\":{},\"items\":[", opts.min_size)?;
        }
    }

    let mut path = tree.path(from);
    // (Entry, length of its folder's path)
    let mut stack = vec![(from, None)];
    let mut children = Vec::new();
    while let Some((e, folder)) = stack.pop() {
        if let Some(len) = folder {
            path.truncate(len);
            path.push('\\');
            path.push_str(tree.name(e));
        }
        let is_folder = tree.kind(e) == EntryKind::Folder;
        let size = tree
            .size(e, SizeKind::OnDisk)
            .max(tree.size(e, SizeKind::Logical));
        if e == from || (size >= opts.min_size && (is_folder || !opts.folders_only)) {
            match opts.format {
                Format::Csv => csv_row(tree, e, &path, out)?,
                Format::Json => {
                    out.write_all(if done.items == 0 { b"\n" } else { b",\n" })?;
                    json_item(tree, e, &path, out)?;
                }
            }
            done.items += 1;
        } else {
            done.left_out += 1;
        }
        children.extend(tree.children(e));
        stack.extend(children.drain(..).rev().map(|c| (c, Some(path.len()))));
    }
    if opts.format == Format::Json {
        writeln!(out, "\n],\"leftOut\":{}}}", done.left_out)?;
    }
    Ok(done)
}

/// [`write`] to a file, which appears (or replaces the one there) only once complete.
pub fn write_file(tree: &Tree, from: EntryId, opts: &Options, to: &Path) -> io::Result<Written> {
    let mut part = to.as_os_str().to_owned();
    part.push(format!(".{}.part", std::process::id()));
    let part = std::path::PathBuf::from(part);
    // Never over a file that is already there.
    let mut out = BufWriter::new(File::create_new(&part)?);
    let done = write(tree, from, opts, &mut out).and_then(|w| {
        out.flush()?;
        out.get_ref().sync_all()?;
        Ok(w)
    });
    drop(out);
    let done = done.and_then(|w| std::fs::rename(&part, to).map(|()| w));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// What a reader should know about the item, if anything.
fn notes(tree: &Tree, e: EntryId) -> Vec<&'static str> {
    let mut n = Vec::new();
    if [UNKNOWN, ORPHANS].contains(&tree.name(e)) && tree.parent(e) == Some(tree.root()) {
        n.push("not a real item");
    }
    if tree.is_cloud_placeholder(e) {
        n.push("online only");
    }
    if tree.hardlink_primary(e).is_some() {
        n.push("hardlink, counted elsewhere");
    }
    if tree.is_unreadable(e) {
        n.push("could not be read");
    } else if tree.is_incomplete(e) {
        n.push("may be larger");
    }
    n
}

fn type_name(tree: &Tree, e: EntryId) -> &'static str {
    match tree.kind(e) {
        EntryKind::Folder => "folder",
        _ => "file",
    }
}

fn csv_row(tree: &Tree, e: EntryId, path: &str, out: &mut impl Write) -> io::Result<()> {
    if path.contains(['"', ',', '\r', '\n']) {
        write!(out, "\"{}\"", path.replace('"', "\"\""))?;
    } else {
        out.write_all(path.as_bytes())?;
    }
    let modified = tree.modified(e).map(|m| iso(m.into(), ' ', ""));
    write!(
        out,
        ",{},{},{},{},{},{}\r\n",
        type_name(tree, e),
        tree.size(e, SizeKind::OnDisk),
        tree.size(e, SizeKind::Logical),
        tree.file_count(e),
        modified.unwrap_or_default(),
        notes(tree, e).join("; ").replace(',', ""),
    )
}

fn json_item(tree: &Tree, e: EntryId, path: &str, out: &mut impl Write) -> io::Result<()> {
    write!(out, "{{\"path\":")?;
    json(out, &path)?;
    write!(
        out,
        ",\"type\":\"{}\",\"onDisk\":{},\"logical\":{},\"files\":{},\"modified\":",
        type_name(tree, e),
        tree.size(e, SizeKind::OnDisk),
        tree.size(e, SizeKind::Logical),
        tree.file_count(e),
    )?;
    json(out, &tree.modified(e).map(|m| iso(m.into(), 'T', "Z")))?;
    write!(out, ",\"notes\":")?;
    json(out, &notes(tree, e))?;
    write!(out, "}}")
}

fn json(out: &mut impl Write, value: &impl serde::Serialize) -> io::Result<()> {
    serde_json::to_writer(out, value).map_err(io::Error::from)
}

/// Unix seconds as a UTC date and time, e.g. `2026-12-24T03:04:05Z`.
fn iso(seconds: u64, between: char, end: &str) -> String {
    let (days, s) = (seconds / 86400, seconds % 86400);
    // Days to a date in the Gregorian calendar, counting years from 1 March.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    format!("{year:04}-{month:02}-{day:02}{between}{h:02}:{m:02}:{s:02}{end}")
}
