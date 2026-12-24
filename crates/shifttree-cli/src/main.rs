//! `shifttree-cli`: scans a folder or drive without admin rights (a Walk Scan), lists
//! what is biggest in it or what changed since a saved scan, and exports it as CSV or
//! JSON. It only ever reads what it scans.

use std::ffi::OsString;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use export::{Format, Options, Written};
use shifttree_core::{ChangeStatus, SizeKind, Snapshot, Tree, compare};

const HELP: &str = "\
Shows what is using space in a folder or drive, and exports it.

Usage: shifttree-cli <folder or saved scan> [options]

  --save <file>       Keep this scan, to compare with later (e.g. monday.snap)
  --since <file>      List what changed since that saved scan, instead of what is
                      biggest; also takes the scans the app saves
  --csv <file>        Export every item as CSV, for a spreadsheet
  --json <file>       Export every item as JSON, for a program
                      (use - as the file to print the export instead)
  --min-size <size>   Leave smaller items out of exports, e.g. 500KB, 10MB
                      (1MB unless you say otherwise; 0 for everything)
  --folders-only      Export folders, not files
  --force             Replace files that already exist
  --top <n>           List the n biggest items or changes (15)
  --help, --version

Ends with 0 when all went well, 1 when it failed, 2 when the options are wrong,
and 3 when it finished but some folders could not be read.
";

#[derive(Debug, PartialEq)]
struct Args {
    folder: PathBuf,
    save: Option<PathBuf>,
    since: Option<PathBuf>,
    exports: Vec<(Format, PathBuf)>,
    min_size: u64,
    folders_only: bool,
    force: bool,
    top: usize,
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        return printed(write!(std::io::stdout(), "{HELP}"));
    }
    if args.iter().any(|a| a == "--version") {
        let version = env!("CARGO_PKG_VERSION");
        return printed(writeln!(std::io::stdout(), "shifttree-cli {version}"));
    }
    let args = match parse(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\nSee shifttree-cli --help.");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(3),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn printed(r: std::io::Result<()>) -> ExitCode {
    if r.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn parse(args: Vec<OsString>) -> Result<Args, String> {
    let mut folder = None;
    let mut out = Args {
        folder: PathBuf::new(),
        save: None,
        since: None,
        exports: Vec::new(),
        min_size: 1 << 20,
        folders_only: false,
        force: false,
        top: 15,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let name = arg.to_string_lossy().into_owned();
        let mut value = || args.next().ok_or(format!("{name} needs a value"));
        match name.as_str() {
            "--save" => out.save = Some(value()?.into()),
            "--since" => out.since = Some(value()?.into()),
            "--csv" => out.exports.push((Format::Csv, value()?.into())),
            "--json" => out.exports.push((Format::Json, value()?.into())),
            "--min-size" => {
                let v = value()?.to_string_lossy().into_owned();
                out.min_size = size(&v).ok_or(format!("{v} is not a size, such as 10MB"))?;
            }
            "--top" => {
                let v = value()?.to_string_lossy().into_owned();
                out.top = v.parse().map_err(|_| format!("{v} is not a number"))?;
            }
            "--folders-only" => out.folders_only = true,
            "--force" => out.force = true,
            _ if name.starts_with("--") => return Err(format!("There is no option {name}")),
            _ if folder.is_some() => {
                return Err("Give one folder; put quotes around a path with spaces".into());
            }
            _ => folder = Some(PathBuf::from(arg)),
        }
    }
    out.folder = folder.ok_or("Say which folder to scan")?;
    let to_screen = out.exports.iter().filter(|(_, f)| is_screen(f)).count();
    if to_screen > 1 {
        return Err("Only one export can be printed".into());
    }
    if to_screen > 0 && out.since.is_some() {
        return Err("--since prints its list, so the export must go to a file".into());
    }
    Ok(out)
}

fn is_screen(file: &Path) -> bool {
    file.as_os_str() == "-"
}

/// `10MB`, `1.5 GB`, `500k` or plain bytes; 1 KB is 1024 bytes, as in Windows.
fn size(text: &str) -> Option<u64> {
    let t = text.trim().to_ascii_lowercase();
    let digits = t.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = match &t[digits.len()..] {
        "" | "b" => 1u64,
        "k" | "kb" => 1 << 10,
        "m" | "mb" => 1 << 20,
        "g" | "gb" => 1 << 30,
        "t" | "tb" => 1 << 40,
        _ => return None,
    };
    let n: f64 = digits.trim().parse().ok()?;
    (n.is_finite() && n >= 0.0).then_some((n * unit as f64) as u64)
}

/// Sizes as ShiftTree shows them.
fn human(n: u64) -> String {
    let mut v = n as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        if v < 1024.0 {
            break;
        }
        v /= 1024.0;
        unit = next;
    }
    if unit == "B" {
        format!("{n} B")
    } else {
        format!("{v:.1} {unit}")
    }
}

/// `D:` alone means the drive, not the folder last used on it.
fn full_path(folder: &Path) -> std::io::Result<PathBuf> {
    let s = folder.to_string_lossy();
    if s.len() == 2 && s.ends_with(':') {
        return Ok(format!("{s}\\").into());
    }
    std::path::absolute(folder)
}

/// A Scan, made now or saved earlier.
struct Scanned {
    snap: Snapshot,
    skipped: Vec<scan_walk::Skipped>,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn open(file: &Path) -> Result<Snapshot, String> {
    let wrong = |e: &dyn std::fmt::Display| format!("Could not open {}: {e}", file.display());
    let f = std::fs::File::open(file).map_err(|e| wrong(&e))?;
    Snapshot::read_from(std::io::BufReader::new(f)).map_err(|e| wrong(&e))
}

/// The file appears (or replaces the one there) only once complete.
fn save(snap: &Snapshot, file: &Path) -> Result<(), String> {
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    let written = std::fs::File::create(&tmp)
        .map_err(Into::into)
        .and_then(|f| snap.write_to(BufWriter::new(f)))
        .and_then(|()| Ok(std::fs::rename(&tmp, file)?));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Could not write {}: {e}", file.display())
    })
}

fn scan(folder: &Path) -> Result<Scanned, String> {
    let folder = full_path(folder).map_err(|e| e.to_string())?;
    if folder.is_file() {
        return Ok(Scanned {
            snap: open(&folder)?,
            skipped: Vec::new(),
        });
    }
    let scan =
        scan_walk::walk(&folder, &scan_walk::WalkOptions::default()).map_err(|e| e.to_string())?;
    let mut tree = scan.tree;
    if folder.parent().is_none()
        && let Some(used) = scan_walk::sys::used_space(&folder)
    {
        tree.add_unknown(used);
    }
    Ok(Scanned {
        snap: Snapshot {
            taken_at: now(),
            tree,
        },
        skipped: scan.skipped,
    })
}

/// Whether every folder could be read.
fn run(args: &Args) -> Result<bool, String> {
    // Before a long scan, not after it.
    let since = args.since.as_deref().map(open).transpose()?;
    for file in args.exports.iter().map(|(_, f)| f).chain(&args.save) {
        if !is_screen(file) && !args.force && file.exists() {
            let file = file.display();
            return Err(format!("{file} already exists; use --force to replace it"));
        }
    }
    let scan = scan(&args.folder)?;
    let tree = &scan.snap.tree;

    // An export on the screen must be the only thing there.
    if let Some(old) = &since {
        list_changes(old, &scan.snap, args.top).map_err(|e| e.to_string())?;
    } else if !args.exports.iter().any(|(_, f)| is_screen(f)) {
        list(tree, args.top).map_err(|e| e.to_string())?;
    }
    for (format, file) in &args.exports {
        let opts = Options {
            format: *format,
            min_size: args.min_size,
            folders_only: args.folders_only,
            scanned_at: Some(scan.snap.taken_at),
        };
        if is_screen(file) {
            let mut out = BufWriter::new(std::io::stdout().lock());
            export::write(tree, tree.root(), &opts, &mut out)
                .and_then(|w| out.flush().map(|()| w))
                .map_err(|e| format!("Could not print the export: {e}"))?;
            continue;
        }
        let Written { items, left_out } = export::write_file(tree, tree.root(), &opts, file)
            .map_err(|e| format!("Could not write {}: {e}", file.display()))?;
        eprintln!(
            "Wrote {items} items to {} ({left_out} left out)",
            file.display()
        );
    }

    if let Some(file) = &args.save {
        save(&scan.snap, file)?;
        eprintln!("Saved the scan to {}", file.display());
    }

    for s in scan.skipped.iter().take(10) {
        eprintln!("Could not read {}: {}", s.path.display(), s.reason);
    }
    if scan.skipped.len() > 10 {
        eprintln!("…and {} more folders", scan.skipped.len() - 10);
    }
    // A saved scan knows that something was left out, but not why.
    let complete = scan.skipped.is_empty() && !tree.is_incomplete(tree.root());
    if !complete && scan.skipped.is_empty() {
        eprintln!("Some folders could not be read when this scan was made");
    }
    Ok(complete)
}

fn signed(old: u64, new: u64) -> String {
    let sign = if new < old { '-' } else { '+' };
    format!("{sign}{}", human(new.abs_diff(old)))
}

/// `3 days`, `5 hours`: how much later one scan was made than the other.
fn time_between(old: u64, new: u64) -> String {
    let s = new.abs_diff(old);
    let (n, unit) = match s {
        0..60 => (s, "second"),
        60..3600 => (s / 60, "minute"),
        3600..172_800 => (s / 3600, "hour"),
        _ => (s / 86_400, "day"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

fn list_changes(old: &Snapshot, new: &Snapshot, top: usize) -> std::io::Result<()> {
    let mut out = BufWriter::new(std::io::stdout().lock());
    let total = |s: &Snapshot| s.tree.size(s.tree.root(), SizeKind::OnDisk);
    let (was, is) = (total(old), total(new));
    let order = if new.taken_at < old.taken_at {
        "earlier"
    } else {
        "later"
    };
    writeln!(
        out,
        "{} in {} ({} -> {}, {} {order})",
        signed(was, is),
        new.tree.path(new.tree.root()),
        human(was),
        human(is),
        time_between(old.taken_at, new.taken_at),
    )?;
    let all = compare(&old.tree, &new.tree);
    let count = all.notable().count();
    for c in all.notable().take(top) {
        let what = match c.status {
            ChangeStatus::Grew => "grew",
            ChangeStatus::Shrank => "shrank",
            ChangeStatus::Added => "new",
            ChangeStatus::Removed => "gone",
        };
        writeln!(out, "{:>11}  {what:<6}  {}", signed(c.old, c.new), c.path)?;
    }
    if count == 0 {
        writeln!(out, "Nothing changed in size")?;
    } else if count > top {
        writeln!(out, "...and {} smaller changes", count - top)?;
    }
    out.flush()
}

fn list(tree: &Tree, top: usize) -> std::io::Result<()> {
    let mut out = BufWriter::new(std::io::stdout().lock());
    let root = tree.root();
    let total = tree.size(root, SizeKind::OnDisk);
    writeln!(
        out,
        "{} in {}, {} files",
        human(total),
        tree.path(root),
        tree.file_count(root)
    )?;
    for e in tree.children(root).take(top) {
        let size = tree.size(e, SizeKind::OnDisk);
        let share = 100.0 * size as f64 / total.max(1) as f64;
        writeln!(out, "{:>10} {share:>5.1}%  {}", human(size), tree.name(e))?;
    }
    let more = tree.children(root).count().saturating_sub(top);
    if more > 0 && top > 0 {
        writeln!(out, "…and {more} smaller items")?;
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Result<Args, String> {
        parse(s.iter().map(OsString::from).collect())
    }

    #[test]
    fn sizes_are_read_as_people_write_them() {
        let cases = [
            ("0", 0),
            ("1500", 1500),
            ("10MB", 10 << 20),
            ("1.5 gb", 3 << 29),
            ("4k", 4096),
        ];
        for (text, want) in cases {
            assert_eq!(size(text), Some(want), "{text}");
        }
        for bad in ["", "MB", "-1", "10 bananas", "1e999", "nan"] {
            assert_eq!(size(bad), None, "{bad}");
        }
    }

    #[test]
    fn options_may_come_in_any_order_and_mistakes_are_named() {
        let a = args(&["--csv", "a.csv", r"D:\x", "--min-size", "0", "--json", "-"]);
        let a = a.unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(a.folder, PathBuf::from(r"D:\x"));
        assert_eq!(
            a.exports,
            [(Format::Csv, "a.csv".into()), (Format::Json, "-".into())]
        );
        assert_eq!((a.min_size, a.top), (0, 15));
        for bad in [
            &["--csv", "a.csv"][..],
            &["x", "--csv"],
            &["x", "--nope"],
            &["x", "y"],
            &["x", "--top", "many"],
            &["x", "--csv", "-", "--json", "-"],
        ] {
            assert!(args(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_drive_letter_alone_is_the_whole_drive() {
        let p = full_path(Path::new("d:")).unwrap_or_default();
        assert_eq!(p, PathBuf::from("d:\\"));
    }
}
