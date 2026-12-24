//! The command-line tool as a person or script runs it.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_shifttree-cli"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap_or_else(|e| unreachable!("{e}"))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A folder `data` with a 200 KB file in a subfolder and a tiny one beside it.
fn sandbox() -> tempfile::TempDir {
    let t =
        tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap_or_else(|e| unreachable!("{e}"));
    let sub = t.path().join("data").join("sub");
    fs::create_dir_all(&sub).unwrap_or_else(|e| unreachable!("{e}"));
    for (p, n) in [
        (sub.join("big.bin"), 200 << 10),
        (t.path().join(r"data\tiny.txt"), 3),
    ] {
        fs::write(p, vec![1u8; n]).unwrap_or_else(|e| unreachable!("{e}"));
    }
    t
}

#[test]
fn it_lists_what_is_biggest() {
    let t = sandbox();
    let o = run(t.path(), &["data"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    let out = text(&o.stdout);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].contains("2 files"), "{out}");
    assert!(
        lines[1].ends_with("sub") && lines[2].ends_with("tiny.txt"),
        "{out}"
    );
}

#[test]
fn it_exports_to_files_and_never_replaces_one_unasked() {
    let t = sandbox();
    let args = [
        "data",
        "--csv",
        "o.csv",
        "--json",
        "o.json",
        "--min-size",
        "100KB",
    ];
    let o = run(t.path(), &args);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    let csv = fs::read_to_string(t.path().join("o.csv")).unwrap_or_default();
    assert!(csv.contains(r"\data\sub\big.bin,file,") && !csv.contains("tiny"));
    let json = fs::read(t.path().join("o.json")).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_slice(&json).unwrap_or_default();
    assert_eq!(v["items"].as_array().map(Vec::len), Some(3));
    assert_eq!(v["leftOut"], 1);

    assert_eq!(run(t.path(), &args).status.code(), Some(1));
    let mut forced = args.to_vec();
    forced.push("--force");
    assert_eq!(run(t.path(), &forced).status.code(), Some(0));
}

#[test]
fn a_printed_export_is_the_only_output() {
    let t = sandbox();
    let o = run(t.path(), &["data", "--json", "-", "--min-size", "0"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| unreachable!("{e}: {}", text(&o.stdout)));
    assert_eq!(v["items"].as_array().map(Vec::len), Some(4));
}

#[test]
fn mistakes_have_their_own_exit_codes() {
    let t = sandbox();
    assert_eq!(run(t.path(), &["data", "--nope"]).status.code(), Some(2));
    assert_eq!(run(t.path(), &["missing"]).status.code(), Some(1));
    assert_eq!(run(t.path(), &["--help"]).status.code(), Some(0));
}
