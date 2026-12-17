//! 3.6 T4: protected paths on this computer (Windows only, no admin needed).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;

use rules::{Places, Protected, Verdict};

fn this_computer() -> (Places, Protected) {
    let places = Places::of_this_computer(vec![(
        PathBuf::from(r"D:\made-up-data"),
        "ShiftTree's data folder".into(),
    )]);
    let protected = Protected::new(&places);
    (places, protected)
}

fn is_forbidden(v: &Verdict) -> bool {
    matches!(v, Verdict::Forbidden(_))
}

#[test]
fn windows_folders_are_looked_up_and_exist() {
    let (p, protected) = this_computer();
    for dir in [&p.windows, &p.program_data, &p.users] {
        assert!(dir.is_dir(), "{}", dir.display());
    }
    assert!(!p.program_files.is_empty() && p.program_files.iter().all(|d| d.is_dir()));
    assert!(p.windows.join("System32").is_dir());
    assert!(!p.profiles.is_empty());
    assert!(p.drives.contains(&'C'));
    let docs = p.moved.iter().find(|(_, n)| n == "Documents");
    assert!(docs.is_some_and(|(d, _)| d.is_dir()), "{:?}", p.moved);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    assert!(
        p.own.iter().any(|(d, _)| Some(d) == exe_dir.as_ref()),
        "install folder"
    );
    for dir in [
        p.windows.join("System32"),
        p.users.clone(),
        PathBuf::from(r"C:\"),
    ] {
        assert!(is_forbidden(&protected.check(&dir)), "{}", dir.display());
    }
    if let Some((d, _)) = docs {
        assert!(is_forbidden(&protected.check(d)), "{}", d.display());
    }
    assert!(is_forbidden(
        &protected.check(Path::new(r"D:\made-up-data\x"))
    ));
}

/// The short 8.3 name of an existing path, from cmd's `%~s` (None if 8.3 names are off).
fn short_name(path: &Path) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    let out = Command::new("cmd")
        .raw_arg(format!(
            "/c for %I in (\"{}\") do @echo %~sI",
            path.display()
        ))
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    s.contains('~').then(|| PathBuf::from(s))
}

#[test]
fn short_names_are_expanded() {
    let (p, protected) = this_computer();
    let pf = &p.program_files[0];
    let Some(short) = short_name(pf) else {
        eprintln!("skipped: 8.3 names are off for {}", pf.display());
        return;
    };
    // By name alone the short name means nothing; on disk it is Program Files.
    assert_eq!(
        protected.verdict(&short),
        Verdict::Allowed,
        "{}",
        short.display()
    );
    assert!(
        is_forbidden(&protected.check(&short)),
        "{}",
        short.display()
    );
    assert!(matches!(
        protected.check(&short.join("SomeMadeUpApp")),
        Verdict::Caution(_)
    ));
    // A short-looking name that does not exist cannot be checked.
    let bogus = PathBuf::from(r"C:\ZZZZZZ~9\x");
    assert!(matches!(protected.check(&bogus), Verdict::Caution(r) if r.contains("couldn't check")));
}

#[test]
fn junctions_are_judged_where_they_lead_and_where_they_are() {
    let (p, protected) = this_computer();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("protected-junctions");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| unreachable!("{e}"));
    let link = dir.join("to-windows");
    let made = Command::new("cmd")
        .args([
            "/c",
            "mklink",
            "/J",
            &link.display().to_string(),
            &p.windows.display().to_string(),
        ])
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(made, "mklink /J failed");

    // The junction itself is only a link in an ordinary folder.
    assert_eq!(protected.check(&link), Verdict::Allowed);
    // Anything through it is really inside Windows.
    let through = link.join("System32");
    assert_eq!(protected.verdict(&through), Verdict::Allowed);
    assert!(is_forbidden(&protected.check(&through)));
    assert!(is_forbidden(
        &protected.check(&link.join("made-up-file.txt"))
    ));

    // A folder that only holds the junction is fine too.
    let _ = std::fs::remove_dir(&link);
    let _ = std::fs::remove_dir_all(&dir);
}
