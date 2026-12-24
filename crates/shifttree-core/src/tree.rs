//! The Tree: every Entry found by one Scan, stored as flat arrays.

use std::collections::HashMap;

/// Index of an Entry inside one Tree. Only meaningful for the Tree that produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(pub(crate) u32);

impl EntryId {
    /// A plain number for passing an Entry across a boundary (e.g. to the UI);
    /// turn it back with [`Tree::entry`].
    pub fn index(self) -> u32 {
        self.0
    }
}

pub(crate) const NONE: u32 = u32::MAX;

/// Name of the virtual folder that holds Orphaned Entries.
pub const ORPHANS: &str = "<Orphaned files>";

/// Name of the Entry holding used space that a Scan of a whole Volume could not
/// attribute to any file. `<` cannot appear in a real Windows name.
pub const UNKNOWN: &str = "<Unknown>";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EntryKind {
    #[default]
    File,
    Folder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeKind {
    OnDisk,
    Logical,
}

/// One Entry as reported by a Scanner, before it is placed in a Tree.
///
/// `key` and `parent` are the Scanner's own identifiers (an MFT record number,
/// or a counter for a Walk Scan); they only need to be unique within one Scan.
#[derive(Debug, Clone, Default)]
pub struct RawEntry {
    pub key: u64,
    pub parent: u64,
    /// The name for display. A name that is not valid Unicode has `\u{FFFD}`
    /// in place of each bad character, and its exact form in `exact_name`.
    pub name: String,
    /// The exact UTF-16 name, only when `name` could not represent it.
    pub exact_name: Option<Vec<u16>>,
    pub kind: EntryKind,
    pub logical: u64,
    pub on_disk: u64,
    /// The contents live in a cloud service and are not on the Volume.
    pub cloud_placeholder: bool,
    /// The file's identity when it may have several names (NTFS: its base MFT record).
    /// Entries sharing one identity are Hardlinks of the same file.
    pub hardlink: Option<u64>,
    /// When its contents last changed, in Unix seconds; 0 when not known.
    pub modified: u32,
}

pub(crate) const CLOUD: u8 = 1;
/// The folder's contents could not be listed.
pub(crate) const UNREADABLE: u8 = 2;
/// The folder is unreadable, contains one, or was otherwise not fully counted.
pub(crate) const INCOMPLETE: u8 = 4;

#[derive(Debug, thiserror::Error)]
pub enum TreeError {
    #[error("the Tree has more than {} Entries", u32::MAX - 1)]
    TooManyEntries,
}

/// Collects RawEntries in any order and turns them into a Tree.
///
/// Entries are written straight into the Tree's own columns as they arrive, so
/// building never holds a second full copy of the Scan.
pub struct TreeBuilder {
    tree: Tree,
    root_key: u64,
    /// Scanner keys and parent keys, by Entry index (index 0 is the root).
    keys: Vec<u64>,
    parent_keys: Vec<u64>,
    /// (file identity, Entry index) for every Entry that may be a Hardlink.
    links: Vec<(u64, u32)>,
    /// (Scanner key, mark) for folders that were not fully counted.
    marks: Vec<(u64, u8)>,
    too_many: bool,
}

impl TreeBuilder {
    pub fn new(volume: impl Into<String>, root_key: u64) -> Self {
        let volume = volume.into();
        let mut tree = Tree::with_capacity(volume.clone(), 0);
        tree.add(&volume, EntryKind::Folder, NONE, 0, 0);
        Self {
            tree,
            root_key,
            keys: vec![root_key],
            parent_keys: vec![root_key],
            links: Vec::new(),
            marks: Vec::new(),
            too_many: false,
        }
    }

    /// Starts from an earlier Scan of the same place, for a Scanner that knows which
    /// parts of it changed. Every Entry keeps its [`EntryId::index`] as its key, so new
    /// Entries need keys from `old.len()` up, and the root's key is 0.
    ///
    /// `left_out` (by index) are Entries that are gone, or that the caller pushes again
    /// with fresh values; pushing one under its old key keeps what is inside it.
    /// `relisted` are folders whose contents the caller has read again, so an old
    /// Unreadable mark no longer counts. The `<Unknown>` Entry is not carried over.
    pub fn from_tree(old: &Tree, left_out: &[bool], relisted: &[bool]) -> Self {
        let mut b = Self::new(old.volume.clone(), 0);
        let is = |list: &[bool], i: usize| list.get(i).copied().unwrap_or(false);
        let unknown = old
            .children(old.root())
            .find(|&c| old.name(c) == UNKNOWN)
            .map(|c| c.0 as usize);
        // Every name of a Hardlink gets its file's size back; `finish` credits one again.
        let mut credited: HashMap<u32, u32> = HashMap::new();
        let mut identity: HashMap<u32, u64> = HashMap::new();
        for &(primary, id) in &old.link_ids {
            identity.insert(primary, id);
        }
        for &(other, primary) in &old.hardlink_primary {
            credited.insert(other, primary);
            if let Some(&id) = identity.get(&primary) {
                identity.insert(other, id);
            }
        }
        let mut exact = old.exact_names.iter().peekable();
        for i in 0..old.len() {
            let exact_name = exact
                .next_if(|(id, _)| *id as usize == i)
                .map(|(_, n)| n.clone());
            if old.flags[i] & UNREADABLE != 0 && !is(relisted, i) {
                b.mark_unreadable(i as u64);
            }
            if i == 0 || is(left_out, i) || unknown == Some(i) {
                continue;
            }
            let id = i as u32;
            let (logical, on_disk) = if old.kind[i] == EntryKind::Folder {
                (0, 0)
            } else {
                let from = credited.get(&id).map_or(i, |&p| p as usize);
                (old.logical[from], old.on_disk[from])
            };
            b.add(
                old.name(EntryId(id)),
                RawEntry {
                    key: u64::from(id),
                    parent: u64::from(old.parent[i]),
                    name: String::new(),
                    exact_name,
                    kind: old.kind[i],
                    logical,
                    on_disk,
                    cloud_placeholder: old.flags[i] & CLOUD != 0,
                    hardlink: identity.get(&id).copied(),
                    modified: old.modified[i],
                },
            );
        }
        b
    }

    pub fn push(&mut self, mut e: RawEntry) {
        let name = std::mem::take(&mut e.name);
        self.add(&name, e);
    }

    /// `e.name` is not looked at.
    fn add(&mut self, name: &str, e: RawEntry) {
        // Leave room for the root and a possible orphan folder.
        if self.tree.len() + 2 >= NONE as usize {
            self.too_many = true;
            return;
        }
        let (on_disk, flags) = if e.cloud_placeholder {
            (0, CLOUD)
        } else {
            (e.on_disk, 0)
        };
        let id = self.tree.add(name, e.kind, NONE, e.logical, on_disk);
        self.tree.flags[id as usize] = flags;
        self.tree.modified[id as usize] = e.modified;
        if let Some(exact) = e.exact_name {
            self.tree.exact_names.push((id, exact));
        }
        self.keys.push(e.key);
        self.parent_keys.push(e.parent);
        if let Some(h) = e.hardlink {
            self.links.push((h, id));
        }
    }

    /// The folder with this key could not be listed: it is Unreadable, and it and
    /// every folder above it are Incomplete. Unknown keys are ignored.
    pub fn mark_unreadable(&mut self, key: u64) {
        self.marks.push((key, UNREADABLE | INCOMPLETE));
    }

    /// Something under this folder was not counted, but no particular folder is to
    /// blame (e.g. damaged MFT records): it and every folder above it are Incomplete.
    pub fn mark_incomplete(&mut self, key: u64) {
        self.marks.push((key, INCOMPLETE));
    }

    pub fn finish(self) -> Result<Tree, TreeError> {
        let TreeBuilder {
            mut tree,
            root_key,
            keys,
            parent_keys,
            mut links,
            marks,
            too_many,
        } = self;
        if too_many {
            return Err(TreeError::TooManyEntries);
        }
        let index = KeyIndex::new(&keys, root_key);
        drop(keys);
        let marks: Vec<(u32, u8)> = marks
            .into_iter()
            .filter_map(|(k, m)| Some((index.get(k)?, m)))
            .collect();
        let mut orphans = NONE;
        for (i, &pk) in parent_keys.iter().enumerate().skip(1) {
            let id = i as u32;
            let parent = match index.get(pk) {
                Some(p) if p != id => p,
                _ => tree.orphan_folder(&mut orphans),
            };
            tree.link(id, parent);
        }
        drop(parent_keys);
        drop(index);
        tree.adopt_parent_loops(&mut orphans);
        for (id, mark) in marks {
            tree.flags[id as usize] |= mark;
        }
        tree.spread_incomplete();

        links.sort_unstable();
        let groups = links
            .chunk_by(|a, b| a.0 == b.0)
            .filter(|g| g.len() > 1)
            .map(|g| (g[0].0, g.iter().map(|&(_, id)| id).collect::<Vec<u32>>()))
            .collect::<Vec<_>>();
        drop(links);
        tree.credit_hardlinks(groups.into_iter());
        tree.roll_up();
        tree.sort_children();
        Ok(tree)
    }
}

/// Maps a Scanner's keys to Entry indexes. Walk Scan keys and MFT record numbers
/// are dense, so a plain array (4 bytes per key) is used when it fits; otherwise a hash map.
enum KeyIndex {
    Dense(Vec<u32>),
    Sparse(HashMap<u64, u32>),
}

impl KeyIndex {
    fn new(keys: &[u64], root_key: u64) -> Self {
        let max = keys.iter().copied().max().unwrap_or(0);
        let dense_limit = (keys.len() as u64)
            .saturating_mul(4)
            .saturating_add(1 << 16);
        if max < dense_limit {
            let mut v = vec![NONE; max as usize + 1];
            for (i, &k) in keys.iter().enumerate() {
                v[k as usize] = i as u32;
            }
            v[root_key as usize] = 0;
            KeyIndex::Dense(v)
        } else {
            let mut m: HashMap<u64, u32> = keys
                .iter()
                .enumerate()
                .map(|(i, &k)| (k, i as u32))
                .collect();
            m.insert(root_key, 0);
            KeyIndex::Sparse(m)
        }
    }

    fn get(&self, key: u64) -> Option<u32> {
        match self {
            KeyIndex::Dense(v) => v
                .get(usize::try_from(key).ok()?)
                .copied()
                .filter(|&i| i != NONE),
            KeyIndex::Sparse(m) => m.get(&key).copied(),
        }
    }
}

/// Turns ids of a Tree into ids of the Tree [`Tree::without`] made from it.
#[derive(Debug, Clone)]
pub struct Remap(Vec<u32>);

impl Remap {
    /// The Entry's new id, or None if it was removed.
    pub fn get(&self, old: EntryId) -> Option<EntryId> {
        self.0
            .get(old.0 as usize)
            .copied()
            .filter(|&i| i != NONE)
            .map(EntryId)
    }
}

/// The complete hierarchy of Entries from one Scan, with sizes rolled up to every folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    pub(crate) volume: String,
    pub(crate) names: String,
    pub(crate) name_start: Vec<u32>,
    pub(crate) name_len: Vec<u32>,
    pub(crate) kind: Vec<EntryKind>,
    pub(crate) parent: Vec<u32>,
    pub(crate) first_child: Vec<u32>,
    pub(crate) next_sibling: Vec<u32>,
    pub(crate) logical: Vec<u64>,
    pub(crate) on_disk: Vec<u64>,
    pub(crate) files: Vec<u64>,
    pub(crate) flags: Vec<u8>,
    /// Unix seconds; for a folder, the newest of it and everything inside. 0: not known.
    pub(crate) modified: Vec<u32>,
    /// (other name, primary name) for every Hardlink that is not credited with the size, sorted.
    pub(crate) hardlink_primary: Vec<(u32, u32)>,
    /// (primary name, file identity) for every group of Hardlinks, sorted. Lets a later
    /// Scan of only what changed tell which files belong to a group.
    pub(crate) link_ids: Vec<(u32, u64)>,
    /// (Entry, exact UTF-16 name) for the rare names that are not valid Unicode, sorted.
    pub(crate) exact_names: Vec<(u32, Vec<u16>)>,
}

impl Tree {
    pub(crate) fn with_capacity(volume: String, n: usize) -> Self {
        Self {
            volume,
            names: String::new(),
            exact_names: Vec::new(),
            name_start: Vec::with_capacity(n),
            name_len: Vec::with_capacity(n),
            kind: Vec::with_capacity(n),
            parent: Vec::with_capacity(n),
            first_child: Vec::with_capacity(n),
            next_sibling: Vec::with_capacity(n),
            logical: Vec::with_capacity(n),
            on_disk: Vec::with_capacity(n),
            files: Vec::with_capacity(n),
            flags: Vec::with_capacity(n),
            modified: Vec::with_capacity(n),
            hardlink_primary: Vec::new(),
            link_ids: Vec::new(),
        }
    }

    fn add(&mut self, name: &str, kind: EntryKind, parent: u32, logical: u64, on_disk: u64) -> u32 {
        let id = self.kind.len() as u32;
        self.name_start.push(self.names.len() as u32);
        self.name_len.push(name.len() as u32);
        self.names.push_str(name);
        self.kind.push(kind);
        self.parent.push(parent);
        self.first_child.push(NONE);
        self.next_sibling.push(NONE);
        self.logical.push(logical);
        self.on_disk.push(on_disk);
        self.files.push(u64::from(kind == EntryKind::File));
        self.flags.push(0);
        self.modified.push(0);
        id
    }

    /// The virtual `<Orphaned files>` folder under the root, created on first use.
    fn orphan_folder(&mut self, slot: &mut u32) -> u32 {
        if *slot == NONE {
            *slot = self.add(ORPHANS, EntryKind::Folder, NONE, 0, 0);
            self.link(*slot, 0);
        }
        *slot
    }

    /// Entries in a parent loop (only possible with a damaged MFT) can't be reached
    /// from the root. Break each loop by moving one member under `<Orphaned files>`.
    fn adopt_parent_loops(&mut self, orphans: &mut u32) {
        let mut seen = vec![false; self.len()];
        self.mark_reachable(0, &mut seen);
        let mut on_path = Vec::new();
        for start in 0..seen.len() {
            if seen[start] {
                continue;
            }
            on_path.clear();
            let mut cur = start as u32;
            while !seen[cur as usize] {
                if on_path.contains(&cur) {
                    self.unlink(cur);
                    let folder = self.orphan_folder(orphans);
                    self.link(cur, folder);
                    seen.resize(self.len(), false);
                    seen[folder as usize] = true;
                    self.mark_reachable(cur, &mut seen);
                    break;
                }
                on_path.push(cur);
                cur = self.parent[cur as usize];
            }
        }
    }

    /// For each group of Hardlinks, keep the size on the alphabetically first path
    /// (case-insensitive) and zero the others so the file is counted once.
    fn credit_hardlinks(&mut self, groups: impl Iterator<Item = (u64, Vec<u32>)>) {
        for (identity, group) in groups {
            let mut by_path: Vec<(String, u32)> = group
                .into_iter()
                .map(|id| (self.path(EntryId(id)).to_lowercase(), id))
                .collect();
            by_path.sort();
            let primary = by_path[0].1;
            self.link_ids.push((primary, identity));
            for &(_, other) in &by_path[1..] {
                let o = other as usize;
                self.logical[o] = 0;
                self.on_disk[o] = 0;
                self.files[o] = 0;
                self.hardlink_primary.push((other, primary));
            }
        }
        self.hardlink_primary.sort_unstable();
        self.link_ids.sort_unstable();
    }

    pub(crate) fn mark_reachable(&self, from: u32, seen: &mut [bool]) {
        let mut stack = vec![from];
        while let Some(id) = stack.pop() {
            seen[id as usize] = true;
            let mut c = self.first_child[id as usize];
            while c != NONE {
                stack.push(c);
                c = self.next_sibling[c as usize];
            }
        }
    }

    fn unlink(&mut self, child: u32) {
        let p = self.parent[child as usize] as usize;
        let after = self.next_sibling[child as usize];
        if self.first_child[p] == child {
            self.first_child[p] = after;
        } else {
            let mut c = self.first_child[p];
            while c != NONE {
                if self.next_sibling[c as usize] == child {
                    self.next_sibling[c as usize] = after;
                    break;
                }
                c = self.next_sibling[c as usize];
            }
        }
        self.next_sibling[child as usize] = NONE;
    }

    pub(crate) fn link(&mut self, child: u32, parent: u32) {
        let (c, p) = (child as usize, parent as usize);
        self.parent[c] = parent;
        self.next_sibling[c] = self.first_child[p];
        self.first_child[p] = child;
    }

    /// Marks every folder above an Incomplete Entry as Incomplete too.
    pub(crate) fn spread_incomplete(&mut self) {
        for i in 0..self.len() {
            if self.flags[i] & INCOMPLETE == 0 {
                continue;
            }
            let mut p = self.parent[i];
            while p != NONE && self.flags[p as usize] & INCOMPLETE == 0 {
                self.flags[p as usize] |= INCOMPLETE;
                p = self.parent[p as usize];
            }
        }
    }

    /// Adds every Entry's sizes and file count into all of its ancestors.
    fn roll_up(&mut self) {
        // Breadth-first order from the root; walking it backwards visits children before parents.
        let mut order = Vec::with_capacity(self.kind.len());
        order.push(0u32);
        let mut i = 0;
        while i < order.len() {
            let mut c = self.first_child[order[i] as usize];
            while c != NONE {
                order.push(c);
                c = self.next_sibling[c as usize];
            }
            i += 1;
        }
        for &id in order.iter().skip(1).rev() {
            let (id, p) = (id as usize, self.parent[id as usize] as usize);
            self.logical[p] += self.logical[id];
            self.on_disk[p] += self.on_disk[id];
            self.files[p] += self.files[id];
            self.modified[p] = self.modified[p].max(self.modified[id]);
        }
    }

    /// Re-links every child list largest first (Size on Disk), ties broken by name.
    pub(crate) fn sort_children(&mut self) {
        // (size, id) side by side, so comparing sizes does not jump around memory.
        let mut kids: Vec<(u64, u32)> = Vec::new();
        for p in 0..self.len() {
            self.sort_children_of(p, &mut kids);
        }
    }

    fn sort_children_of(&mut self, p: usize, kids: &mut Vec<(u64, u32)>) {
        let mut c = self.first_child[p];
        if c == NONE || self.next_sibling[c as usize] == NONE {
            return;
        }
        kids.clear();
        while c != NONE {
            kids.push((self.on_disk[c as usize], c));
            c = self.next_sibling[c as usize];
        }
        // The id tie-break makes the order total, so an unstable sort is exact.
        kids.sort_unstable_by(|&(sa, a), &(sb, b)| {
            sb.cmp(&sa)
                .then_with(|| cmp_folded(self.name(EntryId(a)), self.name(EntryId(b))))
                .then_with(|| a.cmp(&b))
        });
        self.first_child[p] = kids[0].1;
        for w in kids.windows(2) {
            self.next_sibling[w[0].1 as usize] = w[1].1;
        }
        if let Some(&(_, last)) = kids.last() {
            self.next_sibling[last as usize] = NONE;
        }
    }

    /// This Tree without `remove` and everything inside them, as a fresh Scan without
    /// them would find it: the folders above shrink, and when a Hardlink's credited name
    /// goes, a remaining name takes the size (the file is still on disk). The root
    /// cannot be removed. Entries get new ids: [`Remap`] turns old ones into new ones.
    pub fn without(&self, remove: &[EntryId]) -> (Tree, Remap) {
        let n = self.len();
        let mut gone = vec![false; n];
        let mut stack = Vec::new();
        for &r in remove {
            let r = r.0 as usize;
            if r == 0 || r >= n || gone[r] {
                continue;
            }
            stack.push(r as u32);
            while let Some(id) = stack.pop() {
                gone[id as usize] = true;
                let mut c = self.first_child[id as usize];
                while c != NONE {
                    stack.push(c);
                    c = self.next_sibling[c as usize];
                }
            }
        }

        // Each Entry's own sizes, without its children's.
        let (mut own_l, mut own_d, mut own_f) = (
            self.logical.clone(),
            self.on_disk.clone(),
            self.files.clone(),
        );
        for i in 1..n {
            let p = self.parent[i] as usize;
            own_l[p] = own_l[p].saturating_sub(self.logical[i]);
            own_d[p] = own_d[p].saturating_sub(self.on_disk[i]);
            own_f[p] = own_f[p].saturating_sub(self.files[i]);
        }

        // A removed credited name hands its size to the first remaining name.
        let mut heir: HashMap<u32, u32> = HashMap::new();
        for &(other, primary) in &self.hardlink_primary {
            let (o, p) = (other as usize, primary as usize);
            if gone[p] && !gone[o] && !heir.contains_key(&primary) {
                heir.insert(primary, other);
                own_l[o] = own_l[p];
                own_d[o] = own_d[p];
                own_f[o] = own_f[p];
            }
        }

        let mut map = vec![NONE; n];
        let mut t = Tree::with_capacity(self.volume.clone(), n);
        for i in 0..n {
            if gone[i] {
                continue;
            }
            let id = t.add(
                self.name(EntryId(i as u32)),
                self.kind[i],
                NONE,
                own_l[i],
                own_d[i],
            );
            t.files[id as usize] = own_f[i];
            t.flags[id as usize] = self.flags[i];
            // Still the newest of what was there before; close enough for ranking.
            t.modified[id as usize] = self.modified[i];
            map[i] = id;
        }
        // Children keep their order: linking puts each in front, so go backwards.
        let mut kids = Vec::new();
        for p in 0..n {
            if gone[p] {
                continue;
            }
            kids.clear();
            let mut c = self.first_child[p];
            while c != NONE {
                if !gone[c as usize] {
                    kids.push(map[c as usize]);
                }
                c = self.next_sibling[c as usize];
            }
            for &k in kids.iter().rev() {
                t.link(k, map[p]);
            }
        }
        for &(other, primary) in &self.hardlink_primary {
            if gone[other as usize] {
                continue;
            }
            let credited = if gone[primary as usize] {
                match heir.get(&primary) {
                    Some(&h) if h != other => h,
                    _ => continue,
                }
            } else {
                primary
            };
            t.hardlink_primary
                .push((map[other as usize], map[credited as usize]));
        }
        t.hardlink_primary.sort_unstable();
        t.link_ids = self
            .link_ids
            .iter()
            .filter_map(|&(p, id)| {
                let now = if gone[p as usize] { *heir.get(&p)? } else { p };
                Some((map[now as usize], id))
            })
            .collect();
        t.link_ids.sort_unstable();
        t.exact_names = self
            .exact_names
            .iter()
            .filter(|(i, _)| !gone[*i as usize])
            .map(|(i, name)| (map[*i as usize], name.clone()))
            .collect();
        t.roll_up();
        t.sort_children();
        (t, Remap(map))
    }

    pub fn root(&self) -> EntryId {
        EntryId(0)
    }

    /// The Entry at `index` (as given by [`EntryId::index`]), if this Tree has one.
    pub fn entry(&self, index: u32) -> Option<EntryId> {
        ((index as usize) < self.len()).then_some(EntryId(index))
    }

    /// Whether this Entry has any children.
    pub fn has_children(&self, id: EntryId) -> bool {
        self.first_child[id.0 as usize] != NONE
    }

    pub fn volume(&self) -> &str {
        &self.volume
    }

    pub fn len(&self) -> usize {
        self.kind.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kind.is_empty()
    }

    pub fn name(&self, id: EntryId) -> &str {
        let i = id.0 as usize;
        let start = self.name_start[i] as usize;
        &self.names[start..start + self.name_len[i] as usize]
    }

    pub fn kind(&self, id: EntryId) -> EntryKind {
        self.kind[id.0 as usize]
    }

    pub fn parent(&self, id: EntryId) -> Option<EntryId> {
        let p = self.parent[id.0 as usize];
        (p != NONE).then_some(EntryId(p))
    }

    pub fn children(&self, id: EntryId) -> Children<'_> {
        Children {
            tree: self,
            next: self.first_child[id.0 as usize],
        }
    }

    pub fn child_named(&self, id: EntryId, name: &str) -> Option<EntryId> {
        self.children(id)
            .find(|&c| self.name(c).eq_ignore_ascii_case(name))
    }

    pub fn size(&self, id: EntryId, kind: SizeKind) -> u64 {
        match kind {
            SizeKind::OnDisk => self.on_disk[id.0 as usize],
            SizeKind::Logical => self.logical[id.0 as usize],
        }
    }

    /// When it (a folder: anything inside it) last changed, in Unix seconds, if known.
    pub fn modified(&self, id: EntryId) -> Option<u32> {
        Some(self.modified[id.0 as usize]).filter(|&m| m != 0)
    }

    pub fn is_cloud_placeholder(&self, id: EntryId) -> bool {
        self.flags[id.0 as usize] & CLOUD != 0
    }

    /// For a Scan of a whole Volume: adds a `<Unknown>` Entry at the top holding the
    /// Volume's used space that no Entry accounts for (file-system metadata,
    /// Unreadable folders, files that changed during the Scan), so the total
    /// matches what Windows reports. It has Size on Disk only. Nothing is added
    /// when the Tree already accounts for `used_on_disk` or more.
    pub fn add_unknown(&mut self, used_on_disk: u64) {
        let missing = used_on_disk.saturating_sub(self.on_disk[0]);
        if missing == 0 || self.len() + 1 >= NONE as usize {
            return;
        }
        let id = self.add(UNKNOWN, EntryKind::File, NONE, 0, missing);
        self.files[id as usize] = 0;
        self.link(id, 0);
        self.on_disk[0] += missing;
        self.sort_children_of(0, &mut Vec::new());
    }

    /// The folder's contents could not be listed, so it counts as empty.
    pub fn is_unreadable(&self, id: EntryId) -> bool {
        self.flags[id.0 as usize] & UNREADABLE != 0
    }

    /// The folder is Unreadable, contains an Unreadable folder, or was otherwise not
    /// fully counted: its true size may be larger.
    pub fn is_incomplete(&self, id: EntryId) -> bool {
        self.flags[id.0 as usize] & INCOMPLETE != 0
    }

    /// For a Hardlink that is not credited with the file's size, the Entry that is.
    pub fn hardlink_primary(&self, id: EntryId) -> Option<EntryId> {
        let i = self
            .hardlink_primary
            .binary_search_by_key(&id.0, |&(o, _)| o)
            .ok()?;
        Some(EntryId(self.hardlink_primary[i].1))
    }

    /// The file identities ([`RawEntry::hardlink`]) that have several names in this Tree.
    pub fn hardlink_identities(&self) -> impl Iterator<Item = u64> + '_ {
        self.link_ids.iter().map(|&(_, id)| id)
    }

    /// Its [`RawEntry::hardlink`], if the file has several names in this Tree.
    pub fn hardlink_identity(&self, id: EntryId) -> Option<u64> {
        let primary = self.hardlink_primary(id).unwrap_or(id).0;
        let i = self
            .link_ids
            .binary_search_by_key(&primary, |&(p, _)| p)
            .ok()?;
        Some(self.link_ids[i].1)
    }

    pub fn file_count(&self, id: EntryId) -> u64 {
        self.files[id.0 as usize]
    }

    /// The Entry's exact name, as the file system has it. Use this (or [`Tree::os_path`]),
    /// not [`Tree::name`], to open, reveal or delete the item.
    pub fn os_name(&self, id: EntryId) -> std::ffi::OsString {
        match self.exact_names.binary_search_by_key(&id.0, |&(i, _)| i) {
            #[cfg(windows)]
            Ok(i) => std::os::windows::ffi::OsStringExt::from_wide(&self.exact_names[i].1),
            #[cfg(not(windows))]
            Ok(i) => String::from_utf16_lossy(&self.exact_names[i].1).into(),
            Err(_) => self.name(id).into(),
        }
    }

    /// The exact full path, for opening, revealing or deleting the item.
    pub fn os_path(&self, id: EntryId) -> std::path::PathBuf {
        let mut parts = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            parts.push(self.os_name(c));
            cur = self.parent(c);
        }
        parts.reverse();
        let mut out = std::ffi::OsString::new();
        for (i, p) in parts.iter().enumerate() {
            if i > 0 {
                out.push("\\");
            }
            out.push(p);
        }
        out.into()
    }

    /// The full path for display, e.g. `C:\Games\a.pak`. The root's path is the Volume itself.
    pub fn path(&self, id: EntryId) -> String {
        let mut parts = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            parts.push(self.name(c));
            cur = self.parent(c);
        }
        parts.reverse();
        parts.join("\\")
    }
}

pub struct Children<'a> {
    tree: &'a Tree,
    next: u32,
}

impl Iterator for Children<'_> {
    type Item = EntryId;

    fn next(&mut self) -> Option<EntryId> {
        if self.next == NONE {
            return None;
        }
        let id = self.next;
        self.next = self.tree.next_sibling[id as usize];
        Some(EntryId(id))
    }
}

/// Case-insensitive comparison key that does not allocate.
fn fold(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().flat_map(char::to_lowercase)
}

/// Case-insensitive order, the same as comparing [`fold`]s, with a fast path for
/// ASCII names (most of them): for ASCII, Unicode lowercasing is ASCII lowercasing.
fn cmp_folded(a: &str, b: &str) -> std::cmp::Ordering {
    if a.is_ascii() && b.is_ascii() {
        a.bytes()
            .map(|c| c.to_ascii_lowercase())
            .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
    } else {
        fold(a).cmp(fold(b))
    }
}

#[cfg(test)]
mod fold_tests {
    use super::{cmp_folded, fold};

    #[test]
    fn the_ascii_fast_path_orders_exactly_like_full_unicode_folding() {
        let names = [
            "a", "B", "b", "_x", "Z9", "z10", "Äpfel", "apfel", "ÉCOLE", "école", "", "A b", "a_b",
            "ß", "SS", "İ", "i",
        ];
        for x in names {
            for y in names {
                assert_eq!(cmp_folded(x, y), fold(x).cmp(fold(y)), "{x:?} vs {y:?}");
            }
        }
    }
}
