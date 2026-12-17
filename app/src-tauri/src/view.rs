//! What the UI shows for one folder: its biggest children, plus one summary row for
//! the rest, so even a folder with 100k Entries sends only `limit` rows.

use serde::Serialize;
use shifttree_core::{EntryId, EntryKind, SizeKind, Tree};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: u32,
    pub name: String,
    pub is_dir: bool,
    pub on_disk: u64,
    pub logical: u64,
    pub files: u64,
    pub has_children: bool,
    pub cloud: bool,
    /// Its contents could not be listed.
    pub unreadable: bool,
    /// It is unreadable or holds something that is, so its size may be larger.
    pub incomplete: bool,
    /// A Hardlink whose size is credited to another path.
    pub hardlink_of: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct More {
    pub count: usize,
    pub on_disk: u64,
    pub logical: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Crumb {
    pub id: u32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub folder: Row,
    pub path: String,
    /// From the root down to (and including) `folder`.
    pub crumbs: Vec<Crumb>,
    pub rows: Vec<Row>,
    pub more: Option<More>,
}

pub fn row(tree: &Tree, id: EntryId) -> Row {
    Row {
        id: id.index(),
        name: tree.name(id).to_string(),
        is_dir: tree.kind(id) == EntryKind::Folder,
        on_disk: tree.size(id, SizeKind::OnDisk),
        logical: tree.size(id, SizeKind::Logical),
        files: tree.file_count(id),
        has_children: tree.has_children(id),
        cloud: tree.is_cloud_placeholder(id),
        unreadable: tree.is_unreadable(id),
        incomplete: tree.is_incomplete(id),
        hardlink_of: tree.hardlink_primary(id).map(|p| tree.path(p)),
    }
}

/// The Entry at a full path such as `D:\\Users\\Shen` (letter case ignored), if the Scan has it.
pub fn find(tree: &Tree, path: &str) -> Option<EntryId> {
    let root = tree.root();
    let base = tree.name(root);
    let rest = path
        .get(..base.len())
        .filter(|p| p.eq_ignore_ascii_case(base))
        .map(|_| &path[base.len()..])?;
    rest.split(['\\', '/'])
        .filter(|p| !p.is_empty())
        .try_fold(root, |id, part| tree.child_named(id, part))
}

/// The children of `folder`, largest first by `by`, at most `limit` rows.
pub fn list(tree: &Tree, folder: EntryId, by: SizeKind, limit: usize) -> Listing {
    let mut kids: Vec<EntryId> = tree.children(folder).collect();
    if by == SizeKind::Logical {
        // Children are stored largest-first by Size on Disk; re-sort only when asked.
        kids.sort_by_key(|&k| std::cmp::Reverse(tree.size(k, by)));
    }
    let more = (kids.len() > limit).then(|| {
        let rest = &kids[limit..];
        More {
            count: rest.len(),
            on_disk: rest.iter().map(|&k| tree.size(k, SizeKind::OnDisk)).sum(),
            logical: rest.iter().map(|&k| tree.size(k, SizeKind::Logical)).sum(),
            files: rest.iter().map(|&k| tree.file_count(k)).sum(),
        }
    });
    let mut crumbs = Vec::new();
    let mut cur = Some(folder);
    while let Some(c) = cur {
        crumbs.push(Crumb {
            id: c.index(),
            name: tree.name(c).to_string(),
        });
        cur = tree.parent(c);
    }
    crumbs.reverse();
    Listing {
        folder: row(tree, folder),
        path: tree.path(folder),
        crumbs,
        rows: kids.iter().take(limit).map(|&k| row(tree, k)).collect(),
        more,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shifttree_core::{RawEntry, TreeBuilder};

    fn tree() -> Result<Tree, Box<dyn std::error::Error>> {
        let mut b = TreeBuilder::new("C:", 5);
        b.push(RawEntry {
            key: 10,
            parent: 5,
            name: "dir".into(),
            kind: EntryKind::Folder,
            ..RawEntry::default()
        });
        // Size on Disk order: a > b > c > d; Logical order: d > c > b > a.
        for (key, name, on_disk, logical) in [
            (11, "a", 4000, 1),
            (12, "b", 3000, 2),
            (13, "c", 2000, 3),
            (14, "d", 1000, 4),
        ] {
            b.push(RawEntry {
                key,
                parent: 10,
                name: name.into(),
                on_disk,
                logical,
                ..RawEntry::default()
            });
        }
        Ok(b.finish()?)
    }

    #[test]
    fn rows_beyond_the_limit_are_summed_into_one_more_row() -> Result<(), Box<dyn std::error::Error>>
    {
        let t = tree()?;
        let dir = t.child_named(t.root(), "dir").ok_or("no dir")?;
        let l = list(&t, dir, SizeKind::OnDisk, 2);
        assert_eq!(
            l.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(
            l.more,
            Some(More {
                count: 2,
                on_disk: 3000,
                logical: 7,
                files: 2
            })
        );
        assert_eq!(l.path, r"C:\dir");
        assert_eq!(
            l.crumbs.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["C:", "dir"]
        );
        Ok(())
    }

    #[test]
    fn listing_by_logical_size_reorders_the_rows() -> Result<(), Box<dyn std::error::Error>> {
        let t = tree()?;
        let dir = t.child_named(t.root(), "dir").ok_or("no dir")?;
        let l = list(&t, dir, SizeKind::Logical, 10);
        assert_eq!(
            l.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["d", "c", "b", "a"]
        );
        assert_eq!(l.more, None);
        Ok(())
    }
}
