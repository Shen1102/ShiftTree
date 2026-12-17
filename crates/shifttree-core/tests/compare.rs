use shifttree_core::{Change, ChangeStatus::*, EntryKind, RawEntry, Tree, TreeBuilder, compare};

const ROOT: u64 = 5;
const K: u64 = 4096;

/// Builds a tree from `(path, size on disk)` pairs; folders are created as needed.
fn tree(files: &[(&str, u64)]) -> Result<Tree, Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new("C:", ROOT);
    let mut folders: Vec<String> = Vec::new();
    for (key, (path, size)) in (100..).zip(files) {
        let parts: Vec<&str> = path.split('\\').collect();
        let mut parent = ROOT;
        for depth in 0..parts.len() - 1 {
            let folder = parts[..=depth].join("\\");
            let id = match folders.iter().position(|f| *f == folder) {
                Some(i) => i as u64 + 1000,
                None => {
                    folders.push(folder);
                    let id = folders.len() as u64 - 1 + 1000;
                    b.push(RawEntry {
                        key: id,
                        parent,
                        name: parts[depth].into(),
                        kind: EntryKind::Folder,
                        ..RawEntry::default()
                    });
                    id
                }
            };
            parent = id;
        }
        b.push(RawEntry {
            key,
            parent,
            name: parts[parts.len() - 1].into(),
            on_disk: *size,
            logical: *size,
            ..RawEntry::default()
        });
    }
    Ok(b.finish()?)
}

fn change(path: &str, status: shifttree_core::ChangeStatus, old: u64, new: u64) -> Change {
    Change {
        path: path.into(),
        status,
        old,
        new,
    }
}

#[test]
fn comparison_lists_what_grew_shrank_appeared_and_disappeared_biggest_first()
-> Result<(), Box<dyn std::error::Error>> {
    let old = tree(&[
        (r"Games\a", K),
        (r"Games\b", K),
        (r"Old\x", 2 * K),
        ("same", K),
    ])?;
    let new = tree(&[(r"Games\a", 3 * K), (r"New\y", K), ("same", K)])?;

    let c = compare(&old, &new);

    assert_eq!(
        c.changes(),
        [
            change(r"C:\Games\a", Grew, K, 3 * K),
            change(r"C:\Old", Removed, 2 * K, 0),
            // ties in size change are listed by path; C: itself is 5 K before and after
            change(r"C:\Games", Grew, 2 * K, 3 * K),
            change(r"C:\Games\b", Removed, K, 0),
            change(r"C:\New", Added, 0, K),
        ]
    );
    Ok(())
}

#[test]
fn a_moved_or_renamed_file_shows_as_removed_and_added() -> Result<(), Box<dyn std::error::Error>> {
    let old = tree(&[(r"Downloads\movie.mkv", 10 * K)])?;
    let new = tree(&[(r"Videos\movie.mkv", 10 * K)])?;
    let c = compare(&old, &new);
    assert_eq!(c.get(r"C:\Downloads").map(|ch| ch.status), Some(Removed));
    assert_eq!(c.get(r"C:\Videos").map(|ch| ch.status), Some(Added));
    assert!(c.get(r"C:").is_none(), "the Volume total did not change");
    Ok(())
}

#[test]
fn paths_are_matched_case_insensitively_like_windows() -> Result<(), Box<dyn std::error::Error>> {
    let old = tree(&[(r"Users\Docs\a.txt", K)])?;
    let new = tree(&[(r"users\DOCS\a.txt", K)])?;
    assert!(compare(&old, &new).changes().is_empty());
    Ok(())
}

#[test]
fn the_notable_changes_leave_out_folders_that_only_add_up_their_contents()
-> Result<(), Box<dyn std::error::Error>> {
    let old = tree(&[
        (r"games\a.pak", 100 * K),
        (r"games\b.pak", 10 * K),
        (r"tmp\x.tmp", 50 * K),
        ("log.txt", K),
    ])?;
    let new = tree(&[
        (r"games\a.pak", 300 * K),
        (r"games\b.pak", 10 * K),
        (r"games\new\c.pak", 20 * K),
        ("log.txt", 5 * K),
    ])?;
    let c = compare(&old, &new);
    let notable: Vec<(&str, i128)> = c
        .notable()
        .map(|x| (x.path.as_str(), x.delta() / i128::from(K)))
        .collect();
    assert_eq!(
        notable,
        [
            (r"C:\games\a.pak", 200),
            (r"C:\tmp", -50),
            (r"C:\games\new", 20),
            (r"C:\log.txt", 4)
        ],
        "files that changed and whole folders added or removed, biggest first; not C:\\ or C:\\games"
    );
    Ok(())
}
