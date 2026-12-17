mod common;

use std::path::PathBuf;

use common::{run, temp_root, write};
use scan_walk::{WalkOptions, walk};
use shifttree_core::SizeKind;

/// Denies Everyone the right to list a folder; restores it when dropped so cleanup works.
struct Locked(PathBuf);

impl Locked {
    fn new(path: PathBuf) -> Result<Self, Box<dyn std::error::Error>> {
        run(
            "icacls",
            &[path.to_str().ok_or("path")?, "/deny", "*S-1-1-0:(RD)"],
        )?;
        Ok(Self(path))
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        if let Some(p) = self.0.to_str() {
            let _ = run("icacls", &[p, "/remove:d", "*S-1-1-0"]);
        }
    }
}

#[test]
fn folders_that_refuse_access_are_skipped_and_the_scan_carries_on()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    write(&dir.path().join(r"open\a.bin"), 3_000)?;
    write(&dir.path().join(r"locked\secret.bin"), 9_000)?;
    let _lock = Locked::new(dir.path().join("locked"))?;

    let result = walk(dir.path(), &WalkOptions::default())?;

    assert_eq!(result.skipped.len(), 1, "{:?}", result.skipped);
    assert_eq!(result.skipped[0].path, dir.path().join("locked"));
    assert_eq!(
        result.skipped[0].reason.kind(),
        std::io::ErrorKind::PermissionDenied
    );
    let t = &result.tree;
    assert_eq!(t.size(t.root(), SizeKind::Logical), 3_000);
    assert!(
        t.child_named(t.root(), "locked").is_some(),
        "the folder itself is still listed"
    );
    Ok(())
}

#[test]
fn a_folder_that_refuses_access_is_unreadable_and_its_parents_incomplete()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    write(&dir.path().join(r"users\shen\locked\secret.bin"), 9_000)?;
    write(&dir.path().join(r"users\public\a.bin"), 100)?;
    write(&dir.path().join(r"games\b.bin"), 100)?;
    let _lock = Locked::new(dir.path().join(r"users\shen\locked"))?;

    let t = walk(dir.path(), &WalkOptions::default())?.tree;
    let users = t.child_named(t.root(), "users").ok_or("users")?;
    let shen = t.child_named(users, "shen").ok_or("shen")?;
    let locked = t.child_named(shen, "locked").ok_or("locked")?;
    assert!(t.is_unreadable(locked));
    for id in [shen, users, t.root()] {
        assert!(t.is_incomplete(id), "{}", t.path(id));
        assert!(!t.is_unreadable(id), "{}", t.path(id));
    }
    let public = t.child_named(users, "public").ok_or("public")?;
    let games = t.child_named(t.root(), "games").ok_or("games")?;
    assert!(!t.is_incomplete(public));
    assert!(!t.is_incomplete(games));
    Ok(())
}
