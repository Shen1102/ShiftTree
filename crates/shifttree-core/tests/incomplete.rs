//! Unreadable and Incomplete folders (roadmap 1.7).

mod fuzz;

use shifttree_core::{EntryKind, RawEntry, Snapshot, Tree, TreeBuilder};

const ROOT: u64 = 5;

fn folder(key: u64, parent: u64, name: &str) -> RawEntry {
    RawEntry {
        key,
        parent,
        name: name.into(),
        kind: EntryKind::Folder,
        ..RawEntry::default()
    }
}

/// C:\Users\Shen\Locked (unreadable), C:\Users\Public, C:\Games
fn sample() -> TreeBuilder {
    let mut b = TreeBuilder::new("C:", ROOT);
    b.push(folder(10, ROOT, "Users"));
    b.push(folder(11, 10, "Shen"));
    b.push(folder(12, 11, "Locked"));
    b.push(folder(13, 10, "Public"));
    b.push(folder(14, ROOT, "Games"));
    b
}

fn at(t: &Tree, path: &[&str]) -> Result<shifttree_core::EntryId, String> {
    path.iter().try_fold(t.root(), |id, name| {
        t.child_named(id, name).ok_or_else(|| format!("no {name}"))
    })
}

#[test]
fn an_unreadable_folder_marks_every_folder_above_it_incomplete()
-> Result<(), Box<dyn std::error::Error>> {
    let mut b = sample();
    b.mark_unreadable(12);
    let t = b.finish()?;

    let locked = at(&t, &["Users", "Shen", "Locked"])?;
    assert!(t.is_unreadable(locked));
    assert!(t.is_incomplete(locked));
    for path in [&["Users", "Shen"][..], &["Users"], &[]] {
        let id = at(&t, path)?;
        assert!(t.is_incomplete(id), "{path:?} should be incomplete");
        assert!(!t.is_unreadable(id), "{path:?} was read");
    }
    for path in [&["Users", "Public"][..], &["Games"]] {
        assert!(!t.is_incomplete(at(&t, path)?), "{path:?} is complete");
    }
    Ok(())
}

#[test]
fn a_scan_with_nothing_unreadable_is_complete() -> Result<(), Box<dyn std::error::Error>> {
    let t = sample().finish()?;
    assert!(!t.is_incomplete(t.root()));
    assert!(!t.is_unreadable(t.root()));
    Ok(())
}

#[test]
fn the_whole_scan_can_be_marked_incomplete_without_naming_a_folder()
-> Result<(), Box<dyn std::error::Error>> {
    let mut b = sample();
    b.mark_incomplete(ROOT);
    let t = b.finish()?;
    assert!(t.is_incomplete(t.root()));
    assert!(!t.is_unreadable(t.root()));
    assert!(!t.is_incomplete(at(&t, &["Users"])?));
    Ok(())
}

#[test]
fn marks_survive_saving_and_loading() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = sample();
    b.mark_unreadable(12);
    let snap = Snapshot {
        taken_at: 1,
        tree: b.finish()?,
    };
    let mut bytes = Vec::new();
    snap.write_to(&mut bytes)?;
    let back = Snapshot::read_from(bytes.as_slice())?;
    let t = &back.tree;
    assert!(t.is_unreadable(at(t, &["Users", "Shen", "Locked"])?));
    assert!(t.is_incomplete(t.root()));
    assert!(!t.is_incomplete(at(t, &["Games"])?));
    assert_eq!(back, snap);
    Ok(())
}

#[test]
fn a_key_that_is_not_in_the_scan_marks_nothing() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = sample();
    b.mark_unreadable(999);
    let t = b.finish()?;
    assert!(!t.is_incomplete(t.root()));
    Ok(())
}

#[test]
fn a_version_3_snapshot_still_opens_with_nothing_marked() -> Result<(), Box<dyn std::error::Error>>
{
    let mut b = sample();
    b.mark_unreadable(12);
    let snap = Snapshot {
        taken_at: 1,
        tree: b.finish()?,
    };
    let mut bytes = Vec::new();
    snap.write_to(&mut bytes)?;
    // A version 3 body is version 6's without the modified times and the (empty)
    // table of hardlink identities at the end.
    let (body, _) = fuzz::body_of(&bytes);
    let v3 = fuzz::file_of(&body[..body.len() - 4 * snap.tree.len() - 4], 3);
    let back = Snapshot::read_from(v3.as_slice())?;
    assert!(!back.tree.is_incomplete(back.tree.root()));
    assert_eq!(back.tree.len(), snap.tree.len());
    Ok(())
}
