//! T1–T3: the file-type breakdown of a folder and the largest files of one type.

use shifttree_core::{EntryKind, RawEntry, SizeKind, Tree, TreeBuilder};
use treemap::{Ext, Filter, Group, breakdown, largest};

const ROOT: u64 = 1;

struct B {
    b: TreeBuilder,
    next: u64,
}

impl B {
    fn new() -> Self {
        Self {
            b: TreeBuilder::new("T:", ROOT),
            next: 100,
        }
    }
    fn folder(&mut self, parent: u64, name: &str, own: u64) -> u64 {
        self.next += 1;
        self.b.push(RawEntry {
            key: self.next,
            parent,
            name: name.into(),
            kind: EntryKind::Folder,
            on_disk: own,
            logical: own,
            ..RawEntry::default()
        });
        self.next
    }
    fn file(&mut self, parent: u64, name: &str, on_disk: u64, logical: u64) -> u64 {
        self.file_linked(parent, name, on_disk, logical, None)
    }
    fn file_linked(
        &mut self,
        parent: u64,
        name: &str,
        on_disk: u64,
        logical: u64,
        link: Option<u64>,
    ) -> u64 {
        self.next += 1;
        self.b.push(RawEntry {
            key: self.next,
            parent,
            name: name.into(),
            kind: EntryKind::File,
            on_disk,
            logical,
            hardlink: link,
            ..RawEntry::default()
        });
        self.next
    }
    fn done(self) -> Tree {
        self.b.finish().unwrap_or_else(|e| unreachable!("{e}"))
    }
}

/// T:\ v.mp4 1000/900, w.MKV 500/500, docs\(7 own){z.mkv 250/950, e.pdf 300/300, noext 50/50},
/// a.mp3 200/200, .gitignore 10/10, x.verylongextension 5/5, libs\{h1.dll, h2.dll} one
/// file of 400 under two names, empty.txt 0/0; plus 1000 of `<Unknown>`.
fn sample() -> Tree {
    let mut b = B::new();
    b.file(ROOT, "v.mp4", 1000, 900);
    b.file(ROOT, "w.MKV", 500, 500);
    let docs = b.folder(ROOT, "docs", 7);
    b.file(docs, "z.mkv", 250, 950);
    b.file(docs, "e.pdf", 300, 300);
    b.file(docs, "noext", 50, 50);
    b.file(ROOT, "a.mp3", 200, 200);
    b.file(ROOT, ".gitignore", 10, 10);
    b.file(ROOT, "x.verylongextension", 5, 5);
    let libs = b.folder(ROOT, "libs", 0);
    b.file_linked(libs, "h1.dll", 400, 400, Some(77));
    b.file_linked(libs, "h2.dll", 400, 400, Some(77));
    b.file(ROOT, "empty.txt", 0, 0);
    let mut t = b.done();
    let used = t.size(t.root(), SizeKind::OnDisk) + 1000;
    t.add_unknown(used);
    t
}

fn group(b: &treemap::Breakdown, g: Group) -> Option<&treemap::GroupTotal> {
    b.groups.iter().find(|x| x.group == g)
}

#[test]
fn group_sizes_add_up_to_the_folder_in_both_size_kinds() {
    let t = sample();
    for by in [SizeKind::OnDisk, SizeKind::Logical] {
        let b = breakdown(&t, t.root(), by);
        let sum: u64 = b.groups.iter().map(|g| g.size).sum();
        assert_eq!(sum, t.size(t.root(), by), "{by:?}");
        for g in &b.groups {
            let ext_sum: u64 = g.exts.iter().map(|e| e.size).sum();
            assert_eq!(ext_sum, g.size, "{:?} {by:?}", g.group);
        }
        let sizes: Vec<u64> = b.groups.iter().map(|g| g.size).collect();
        assert!(
            sizes.windows(2).all(|w| w[0] >= w[1]),
            "largest first: {sizes:?}"
        );
    }
}

#[test]
fn groups_count_files_and_a_hardlinked_file_once() {
    let t = sample();
    let b = breakdown(&t, t.root(), SizeKind::OnDisk);
    let video = group(&b, Group::Video).map(|g| (g.size, g.files));
    assert_eq!(video, Some((1750, 3)));
    let programs = group(&b, Group::Programs).map(|g| (g.size, g.files));
    assert_eq!(programs, Some((400, 1)));
    let unknown = group(&b, Group::Unknown).map(|g| (g.size, g.files));
    assert_eq!(unknown, Some((1000, 0)));
    // The empty file is counted although it takes no space.
    let text = group(&b, Group::TextData).map(|g| (g.size, g.files));
    assert_eq!(text, Some((0, 1)));
}

#[test]
fn a_folders_own_space_is_its_own_row() {
    let t = sample();
    let b = breakdown(&t, t.root(), SizeKind::OnDisk);
    let other = group(&b, Group::Other).unwrap_or_else(|| unreachable!("no Other group"));
    let own = other
        .exts
        .iter()
        .find(|e| e.ext == Ext::FolderData)
        .map(|e| (e.size, e.files));
    assert_eq!(own, Some((7, 0)));
}

#[test]
fn extensions_ignore_case_and_odd_names_have_none() {
    let t = sample();
    let b = breakdown(&t, t.root(), SizeKind::OnDisk);
    let video = group(&b, Group::Video).unwrap_or_else(|| unreachable!("no Video group"));
    let exts: Vec<(Ext, u64, u64)> = video
        .exts
        .iter()
        .map(|e| (e.ext.clone(), e.size, e.files))
        .collect();
    assert_eq!(
        exts,
        vec![
            (Ext::Named("mp4".into()), 1000, 1),
            (Ext::Named("mkv".into()), 750, 2)
        ]
    );
    let other = group(&b, Group::Other).unwrap_or_else(|| unreachable!("no Other group"));
    let none = other
        .exts
        .iter()
        .find(|e| e.ext == Ext::None)
        .map(|e| (e.size, e.files));
    // noext, .gitignore, x.verylongextension
    assert_eq!(none, Some((65, 3)));
}

#[test]
fn past_fifty_extensions_the_rest_are_summed() {
    let mut b = B::new();
    for i in 1..=60u64 {
        b.file(ROOT, &format!("f.q{i}"), i, i);
    }
    let t = b.done();
    let br = breakdown(&t, t.root(), SizeKind::OnDisk);
    let other = group(&br, Group::Other).unwrap_or_else(|| unreachable!("no Other group"));
    assert_eq!(other.exts.len(), 51);
    assert_eq!(other.exts[0].ext, Ext::Named("q60".into()));
    let last = &other.exts[50];
    // q1..q10 are the smallest: 1 + 2 + … + 10.
    assert_eq!(
        (last.ext.clone(), last.size, last.files),
        (Ext::Rest, 55, 10)
    );
}

#[test]
fn the_largest_files_of_a_type_come_largest_first_with_a_limit() {
    let t = sample();
    let names = |ids: Vec<shifttree_core::EntryId>| {
        ids.into_iter()
            .map(|i| t.name(i).to_owned())
            .collect::<Vec<_>>()
    };
    let video = Filter::group(Group::Video);
    assert_eq!(
        names(largest(&t, t.root(), SizeKind::OnDisk, &video, 1000)),
        ["v.mp4", "w.MKV", "z.mkv"]
    );
    assert_eq!(
        names(largest(&t, t.root(), SizeKind::Logical, &video, 1000)),
        ["z.mkv", "v.mp4", "w.MKV"]
    );
    assert_eq!(
        names(largest(&t, t.root(), SizeKind::OnDisk, &video, 1)),
        ["v.mp4"]
    );
    let mkv = Filter::ext(Group::Video, Ext::Named("mkv".into()));
    assert_eq!(
        names(largest(&t, t.root(), SizeKind::OnDisk, &mkv, 1000)),
        ["w.MKV", "z.mkv"]
    );
    let none = Filter::ext(Group::Other, Ext::None);
    assert_eq!(
        names(largest(&t, t.root(), SizeKind::OnDisk, &none, 1000)),
        ["noext", ".gitignore", "x.verylongextension"]
    );
}

#[test]
fn the_largest_files_skip_other_folders_and_uncredited_hardlinks() {
    let t = sample();
    let names = |ids: Vec<shifttree_core::EntryId>| {
        ids.into_iter()
            .map(|i| t.name(i).to_owned())
            .collect::<Vec<_>>()
    };
    let docs = t
        .child_named(t.root(), "docs")
        .unwrap_or_else(|| unreachable!("no docs"));
    let video = Filter::group(Group::Video);
    assert_eq!(
        names(largest(&t, docs, SizeKind::OnDisk, &video, 1000)),
        ["z.mkv"]
    );
    let programs = Filter::group(Group::Programs);
    assert_eq!(
        largest(&t, t.root(), SizeKind::OnDisk, &programs, 1000).len(),
        1
    );
}
