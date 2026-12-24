//! Finding the same items again in a later Tree.
use shifttree_core::{EntryId, EntryKind, Follow, RawEntry, Tree, TreeBuilder};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// (path, size); sizes decide the order, so ids differ between the Trees.
fn tree(files: &[(&str, u64)]) -> Res<Tree> {
    let mut b = TreeBuilder::new("C:", 0);
    let mut folders = vec![String::new()];
    let mut key = 1000;
    for (path, size) in files {
        let mut parent = 0;
        let mut so_far = String::new();
        let parts: Vec<&str> = path.split('\\').collect();
        for (i, part) in parts.iter().enumerate() {
            so_far = format!("{so_far}\\{part}");
            let file = i + 1 == parts.len();
            let known = folders.iter().position(|f| *f == so_far);
            if let Some(k) = known.filter(|_| !file) {
                parent = k as u64;
                continue;
            }
            key += 1;
            let mine = if file { key } else { folders.len() as u64 };
            b.push(RawEntry {
                key: mine,
                parent,
                name: (*part).into(),
                kind: if file {
                    EntryKind::File
                } else {
                    EntryKind::Folder
                },
                on_disk: if file { *size } else { 0 },
                logical: if file { *size } else { 0 },
                ..RawEntry::default()
            });
            if !file {
                folders.push(so_far.clone());
                parent = mine;
            }
        }
    }
    Ok(b.finish()?)
}

fn at(t: &Tree, path: &str) -> Res<EntryId> {
    path.split('\\')
        .try_fold(t.root(), |id, part| t.child_named(id, part))
        .ok_or_else(|| format!("no {path}").into())
}

#[test]
fn items_are_found_again_by_path_whatever_their_ids() -> Res<()> {
    let old = tree(&[(r"a\one", 9), (r"a\b\two", 5), (r"c\one", 1)])?;
    let new = tree(&[(r"c\one", 100), (r"a\b\two", 50), (r"a\one", 2), ("x", 70)])?;
    let mut f = Follow::new(&old, &new);
    for path in [r"a\b\two", r"a\one", r"c\one", r"a\b", "a", "c"] {
        let (was, now) = (at(&old, path)?, at(&new, path)?);
        assert_eq!(f.find(was), Some(now), "{path}");
        assert_eq!(f.nearest(was), now, "{path}");
    }
    assert_eq!(f.find(old.root()), Some(new.root()));
    Ok(())
}

#[test]
fn for_what_is_gone_there_is_the_nearest_folder_above() -> Res<()> {
    let old = tree(&[
        (r"a\b\c\deep", 9),
        (r"a\other", 5),
        (r"gone\x", 1),
        (r"a\kind", 3),
    ])?;
    // `kind` is a folder now, so not the same item.
    let new = tree(&[(r"a\other", 5), (r"a\kind\in", 3)])?;
    let mut f = Follow::new(&old, &new);
    assert_eq!(f.find(at(&old, r"a\b\c\deep")?), None);
    assert_eq!(f.nearest(at(&old, r"a\b\c\deep")?), at(&new, "a")?);
    assert_eq!(f.nearest(at(&old, r"gone\x")?), new.root());
    assert_eq!(f.find(at(&old, r"a\kind")?), None);
    Ok(())
}
