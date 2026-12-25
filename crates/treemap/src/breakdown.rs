//! The file-type breakdown of a folder (feature 2.6) and the largest files of one
//! type or age, for the side panel and its filter.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

use shifttree_core::{EntryId, EntryKind, SizeKind, Tree, UNKNOWN};

use crate::groups::{Group, ext_of, group_of};

/// At most this many named extensions per group; the rest are summed as [`Ext::Rest`].
pub const MAX_EXTS: usize = 50;

/// One row under a group in the breakdown.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Ext {
    /// A lower-case extension without the dot, e.g. `mp4`.
    Named(String),
    /// Files without a usable extension (`README`, `.gitignore`, `a.verylongname`).
    None,
    /// The named extensions past the first [`MAX_EXTS`], summed.
    Rest,
    /// Space a folder takes itself (its index), not counted in any file.
    FolderData,
}

/// What the treemap and the list are filtered to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    /// One group, or one extension in it.
    Type { group: Group, ext: Option<Ext> },
    /// Files last changed in this time (Unix seconds, both ends included; 0 is a file
    /// whose date is not known).
    Changed { from: u32, to: u32 },
}

impl Filter {
    pub fn group(group: Group) -> Self {
        Self::Type { group, ext: None }
    }
    pub fn ext(group: Group, ext: Ext) -> Self {
        Self::Type {
            group,
            ext: Some(ext),
        }
    }
}

/// Answers for one file after another whether a [`Filter`] shows it.
pub(crate) struct Matcher<'t, 'f> {
    filter: &'f Filter,
    classes: Classes<'t>,
    /// Per class of file: it is shown.
    shown: Vec<bool>,
}

impl<'t, 'f> Matcher<'t, 'f> {
    pub(crate) fn new(tree: &'t Tree, filter: &'f Filter) -> Self {
        Self {
            filter,
            classes: Classes::new(tree),
            shown: Vec::new(),
        }
    }

    pub(crate) fn matches(&mut self, file: EntryId) -> bool {
        match self.filter {
            Filter::Changed { from, to } => {
                (*from..=*to).contains(&self.classes.tree.modified(file).unwrap_or(0))
            }
            Filter::Type { group, ext } => {
                let c = self.classes.of(file) as usize;
                while self.shown.len() < self.classes.list.len() {
                    let (g, e) = &self.classes.list[self.shown.len()];
                    let shown = g == group && ext.as_ref().is_none_or(|x| x == e);
                    self.shown.push(shown);
                }
                self.shown[c]
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtTotal {
    pub ext: Ext,
    pub size: u64,
    pub files: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupTotal {
    pub group: Group,
    pub size: u64,
    pub files: u64,
    /// Largest first; [`Ext::Rest`], when present, last.
    pub exts: Vec<ExtTotal>,
}

/// Space by file type under one folder. The groups' sizes add up to the folder's size.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Breakdown {
    /// Largest first; groups with no files and no space are left out.
    pub groups: Vec<GroupTotal>,
}

/// The group and extension of a file Entry.
pub fn classify(tree: &Tree, id: EntryId) -> (Group, Ext) {
    let name = tree.name(id);
    if name == UNKNOWN {
        return (Group::Unknown, Ext::None);
    }
    let ext = ext_of(name).map_or(Ext::None, |e| Ext::Named(e.to_ascii_lowercase()));
    (group_of(name), ext)
}

/// FNV-1a, for the short extension strings: much cheaper than the default hasher.
#[derive(Default)]
struct Fnv(u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 {
            0xcbf2_9ce4_8422_2325
        } else {
            self.0
        };
        for &b in bytes {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = h;
    }
}

/// Classifies files by extension once per distinct extension (as written), then
/// answers from a cache: a Scan has millions of files but a few thousand extensions.
pub(crate) struct Classes<'t> {
    tree: &'t Tree,
    by_ext: HashMap<&'t str, u32, BuildHasherDefault<Fnv>>,
    /// Each class's group and extension.
    pub list: Vec<(Group, Ext)>,
}

const NO_EXT: u32 = 0;
const UNKNOWN_CLASS: u32 = 1;

impl<'t> Classes<'t> {
    pub(crate) fn new(tree: &'t Tree) -> Self {
        Self {
            tree,
            by_ext: HashMap::default(),
            list: vec![(Group::Other, Ext::None), (Group::Unknown, Ext::None)],
        }
    }

    /// The class of a file Entry.
    pub(crate) fn of(&mut self, id: EntryId) -> u32 {
        let name = self.tree.name(id);
        let Some(ext) = ext_of(name) else {
            return if name == UNKNOWN {
                UNKNOWN_CLASS
            } else {
                NO_EXT
            };
        };
        if ext.eq_ignore_ascii_case("sys") {
            // Some `.sys` files are Windows' own (pagefile.sys); decide by the whole name.
            let c = classify(self.tree, id);
            return match self.list.iter().position(|x| *x == c) {
                Some(i) => i as u32,
                None => self.add(c),
            };
        }
        if let Some(&c) = self.by_ext.get(ext) {
            return c;
        }
        let c = self.add(classify(self.tree, id));
        self.by_ext.insert(ext, c);
        c
    }

    fn add(&mut self, c: (Group, Ext)) -> u32 {
        self.list.push(c);
        (self.list.len() - 1) as u32
    }
}

/// Calls `f` for every Entry under `root`, `root` included.
pub(crate) fn each_under(tree: &Tree, root: EntryId, mut f: impl FnMut(EntryId)) {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        f(id);
        stack.extend(tree.children(id));
    }
}

/// Adds up the space and file count of every file under `root` by group and extension.
pub fn breakdown(tree: &Tree, root: EntryId, by: SizeKind) -> Breakdown {
    let mut classes = Classes::new(tree);
    // (size, files) per class, and the folders' own space.
    let mut per_class: Vec<(u64, u64)> = Vec::new();
    let mut folder_data = 0u64;
    each_under(tree, root, |id| {
        let size = tree.size(id, by);
        if tree.kind(id) == EntryKind::File {
            let c = classes.of(id) as usize;
            if per_class.len() <= c {
                per_class.resize(c + 1, (0, 0));
            }
            per_class[c].0 += size;
            per_class[c].1 += tree.file_count(id);
        } else {
            let inside: u64 = tree.children(id).map(|c| tree.size(c, by)).sum();
            folder_data += size.saturating_sub(inside);
        }
    });
    let mut totals: Vec<HashMap<Ext, (u64, u64)>> = vec![HashMap::new(); Group::ALL.len()];
    for ((group, ext), &(size, files)) in classes.list.iter().zip(&per_class) {
        if size > 0 || files > 0 {
            let t = totals[*group as usize].entry(ext.clone()).or_insert((0, 0));
            t.0 += size;
            t.1 += files;
        }
    }
    if folder_data > 0 {
        totals[Group::Other as usize].insert(Ext::FolderData, (folder_data, 0));
    }

    let mut groups: Vec<GroupTotal> = Group::ALL
        .iter()
        .zip(totals)
        .filter_map(|(&group, map)| {
            let (mut named, mut others): (Vec<ExtTotal>, Vec<ExtTotal>) = map
                .into_iter()
                .map(|(ext, (size, files))| ExtTotal { ext, size, files })
                .partition(|e| matches!(e.ext, Ext::Named(_)));
            let order = |a: &ExtTotal, b: &ExtTotal| {
                b.size
                    .cmp(&a.size)
                    .then(b.files.cmp(&a.files))
                    .then(a.ext.cmp(&b.ext))
            };
            named.sort_by(order);
            let rest = (named.len() > MAX_EXTS).then(|| {
                named.drain(MAX_EXTS..).fold(
                    ExtTotal {
                        ext: Ext::Rest,
                        size: 0,
                        files: 0,
                    },
                    |mut acc, e| {
                        acc.size += e.size;
                        acc.files += e.files;
                        acc
                    },
                )
            });
            others.append(&mut named);
            others.sort_by(order);
            others.extend(rest);
            let size = others.iter().map(|e| e.size).sum();
            let files = others.iter().map(|e| e.files).sum();
            (size > 0 || files > 0).then_some(GroupTotal {
                group,
                size,
                files,
                exts: others,
            })
        })
        .collect();
    groups.sort_by(|a, b| b.size.cmp(&a.size).then(b.files.cmp(&a.files)));
    Breakdown { groups }
}

/// The `limit` largest files under `root` that match `filter`, largest first.
/// Files that take no space (including Hardlinks credited elsewhere) are left out.
pub fn largest(
    tree: &Tree,
    root: EntryId,
    by: SizeKind,
    filter: &Filter,
    limit: usize,
) -> Vec<EntryId> {
    if limit == 0 {
        return Vec::new();
    }
    let mut matcher = Matcher::new(tree, filter);
    // A min-heap of the best `limit` so far: (size, earlier index wins ties).
    let mut heap: BinaryHeap<Reverse<(u64, Reverse<u32>)>> = BinaryHeap::with_capacity(limit + 1);
    each_under(tree, root, |id| {
        if tree.kind(id) != EntryKind::File {
            return;
        }
        let size = tree.size(id, by);
        if size == 0 {
            return;
        }
        if let Some(Reverse((min, _))) = heap.peek()
            && heap.len() >= limit
            && size <= *min
        {
            return;
        }
        if !matcher.matches(id) {
            return;
        }
        heap.push(Reverse((size, Reverse(id.index()))));
        if heap.len() > limit {
            heap.pop();
        }
    });
    let mut out: Vec<(u64, u32)> = heap
        .into_iter()
        .map(|Reverse((s, Reverse(i)))| (s, i))
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    out.into_iter().filter_map(|(_, i)| tree.entry(i)).collect()
}
