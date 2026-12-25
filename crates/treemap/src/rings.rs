//! The sunburst layout: the folder in view is the centre, each level below it one ring,
//! and every item an arc whose length is its share of its folder.

use std::collections::HashMap;

use shifttree_core::{EntryId, EntryKind, SizeKind, Tree, UNKNOWN};

use crate::breakdown::{Classes, Filter};
use crate::groups::{Group, group_of};
use crate::layout::{NO_PARENT, Options, marks_for};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArcKind {
    File,
    /// The children of one folder that were too small to draw, as one arc.
    More,
    /// The `<Unknown>` Entry: used space the Scan could not attribute.
    Unknown,
    Folder,
}

/// One drawn arc.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arc {
    /// Where it starts and ends, in turns (0–1) clockwise from the top.
    pub start: f32,
    pub end: f32,
    /// The Entry; for `More`, the folder whose small children it holds.
    pub id: u32,
    /// Index of its folder's arc in [`Rings::arcs`], or [`NO_PARENT`] in the first ring.
    pub parent: u32,
    /// For `More`: how many children it holds; otherwise 0.
    pub count: u32,
    /// The size it stands for, in the laid-out size kind.
    pub size: u64,
    /// File-type colour group ([`crate::Group`]); a folder has the one filling most of it.
    pub group: u8,
    /// 1 for children of the folder in view, 2 below them, and so on.
    pub ring: u8,
    pub kind: ArcKind,
    /// It matches the filter, or there is none; for folders and `More`, something in it does.
    pub matched: bool,
    /// It is reclaimable space (drawn hatched); for `More`, everything it covers is.
    pub reclaimable: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rings {
    /// Ring by ring from the inside, each ring clockwise.
    pub arcs: Vec<Arc>,
    pub rings: u8,
    /// Radius of the centre, which stands for the folder in view (px).
    pub hole: f32,
    /// Thickness of one ring (px).
    pub width: f32,
}

/// An item whose arc would be shorter than this (px, at mid-ring) joins the smaller items.
const MIN_ARC: f32 = 3.0;
/// Rings are at least this thick (px), and there are at most [`MAX_RINGS`].
const MIN_WIDTH: f32 = 24.0;
const MAX_RINGS: f32 = 8.0;
/// Space kept clear around the outermost ring (px).
const MARGIN: f32 = 6.0;
/// The centre's radius, in rings.
const HOLE: f32 = 1.4;

/// Lays out `root`'s contents as rings in an `opts.width` × `opts.height` view.
/// `min_area` and `max_tiles` do not apply: arcs are limited by their length.
pub fn rings(tree: &Tree, root: EntryId, opts: &Options) -> Rings {
    let radius = opts.width.min(opts.height) / 2.0 - MARGIN;
    if radius <= 0.0 {
        return Rings::default();
    }
    let marks = marks_for(tree, root, opts);
    let most = (radius / MIN_WIDTH - HOLE).floor().clamp(2.0, MAX_RINGS) as u8;
    let mut out = lay_out(tree, root, opts, radius, most, marks.as_deref());
    if out.rings < most {
        // A shallow folder: fewer, thicker rings. That may make room for a deeper item,
        // which then stays a folder without its contents.
        out = lay_out(tree, root, opts, radius, out.rings.max(1), marks.as_deref());
    }
    colour_folders(tree, root, opts.by, &mut out.arcs);
    if let Some(Filter::Type { group, .. }) = opts.filter {
        // Folders lead to the files looked for, whatever else fills them.
        for a in &mut out.arcs {
            if a.kind == ArcKind::Folder && a.matched {
                a.group = group as u8;
            }
        }
    }
    out
}

fn lay_out(
    tree: &Tree,
    root: EntryId,
    opts: &Options,
    radius: f32,
    most: u8,
    marks: Option<&[bool]>,
) -> Rings {
    let marked = |id: EntryId| marks.is_none_or(|m| m[id.index() as usize]);
    let reclaim = opts.reclaim.as_deref();
    let hatched =
        |id: EntryId| reclaim.is_some_and(|m| m.get(id.index() as usize).copied().unwrap_or(false));
    let width = radius / (f32::from(most) + HOLE);
    let hole = width * HOLE;
    let mut arcs: Vec<Arc> = Vec::new();
    // (folder, its arc, start, end), taken in order so each ring goes round clockwise.
    let mut folders = std::collections::VecDeque::from([(root, NO_PARENT, 0.0f64, 1.0f64)]);
    let mut kids: Vec<(u64, EntryId)> = Vec::new();
    while let Some((folder, parent, from, to)) = folders.pop_front() {
        let ring = arcs.get(parent as usize).map_or(1, |a| a.ring + 1);
        kids.clear();
        kids.extend(
            tree.children(folder)
                .map(|c| (tree.size(c, opts.by), c))
                .filter(|&(s, _)| s > 0),
        );
        if opts.by != SizeKind::OnDisk {
            // Children are stored largest first by Size on Disk only.
            kids.sort_by_key(|&(s, _)| std::cmp::Reverse(s));
        }
        let total: u64 = kids.iter().map(|&(s, _)| s).sum();
        if total == 0 {
            continue;
        }
        let turn = (to - from) / total as f64;
        let mid = hole + width * (f32::from(ring) - 0.5);
        let px = turn * f64::from(mid) * std::f64::consts::TAU;
        let kept = kids
            .iter()
            .position(|&(s, _)| (s as f64 * px) < f64::from(MIN_ARC))
            .unwrap_or(kids.len());
        // Positions come from running totals, so rounding never adds up.
        let mut before = 0u64;
        let mut place = |size: u64| {
            let start = from + before as f64 * turn;
            before += size;
            (start, from + before as f64 * turn)
        };
        for &(size, id) in &kids[..kept] {
            let (start, end) = place(size);
            let is_folder = tree.kind(id) == EntryKind::Folder;
            let unknown = !is_folder && tree.name(id) == UNKNOWN;
            if is_folder && ring < most && tree.has_children(id) {
                folders.push_back((id, arcs.len() as u32, start, end));
            }
            let (kind, group) = if is_folder {
                (ArcKind::Folder, Group::Other)
            } else if unknown {
                (ArcKind::Unknown, Group::Unknown)
            } else {
                (ArcKind::File, group_of(tree.name(id)))
            };
            arcs.push(Arc {
                start: start as f32,
                end: end as f32,
                id: id.index(),
                parent,
                count: 0,
                size,
                group: group as u8,
                ring,
                kind,
                matched: marked(id),
                reclaimable: hatched(id),
            });
        }
        let rest = &kids[kept..];
        if !rest.is_empty() {
            let size = rest.iter().map(|&(s, _)| s).sum();
            let (start, end) = place(size);
            arcs.push(Arc {
                start: start as f32,
                end: end as f32,
                id: folder.index(),
                parent,
                count: rest.len() as u32,
                size,
                // Coloured like its largest file, drawn muted.
                group: rest
                    .iter()
                    .find(|&&(_, c)| tree.kind(c) == EntryKind::File)
                    .map_or(Group::Other, |&(_, c)| group_of(tree.name(c)))
                    as u8,
                ring,
                kind: ArcKind::More,
                matched: rest.iter().any(|&(_, c)| marked(c)),
                reclaimable: rest.iter().all(|&(_, c)| hatched(c)),
            });
        }
    }
    Rings {
        rings: arcs.last().map_or(0, |a| a.ring),
        arcs,
        hole,
        width,
    }
}

/// Gives every folder arc the file type that takes the most space inside it.
fn colour_folders(tree: &Tree, root: EntryId, by: SizeKind, arcs: &mut [Arc]) {
    let drawn: HashMap<u32, u32> = (0u32..)
        .zip(arcs.iter())
        .filter(|(_, a)| a.kind == ArcKind::Folder)
        .map(|(i, a)| (a.id, i))
        .collect();
    let mut totals = vec![[0u64; Group::ALL.len()]; arcs.len()];
    let mut classes = Classes::new(tree);
    // Each file counts for the innermost folder drawn around it.
    let mut stack = vec![(root, NO_PARENT)];
    while let Some((folder, owner)) = stack.pop() {
        for id in tree.children(folder) {
            if tree.kind(id) == EntryKind::Folder {
                let own = drawn.get(&id.index()).copied().unwrap_or(owner);
                if own != NO_PARENT {
                    stack.push((id, own));
                }
            } else if let Some(t) = totals.get_mut(owner as usize) {
                let class = classes.of(id) as usize;
                t[classes.list[class].0 as usize] += tree.size(id, by);
            }
        }
    }
    // Folders come after the ones they are in, so going backwards adds them all up.
    for i in (0..arcs.len()).rev() {
        if arcs[i].kind != ArcKind::Folder {
            continue;
        }
        let mine = totals[i];
        if let Some(up) = totals.get_mut(arcs[i].parent as usize) {
            for (u, m) in up.iter_mut().zip(mine) {
                *u += m;
            }
        }
        let mut best = 0;
        for (g, &size) in mine.iter().enumerate() {
            if size > mine[best] {
                best = g;
            }
        }
        arcs[i].group = best as u8;
    }
}

pub const RINGS_HEADER_BYTES: usize = 24;
pub const ARC_BYTES: usize = 28;

/// An arc gets its name sent when it is at least this long (px, at mid-ring).
const LABEL_MIN: f32 = 28.0;

/// The binary layout app/src/lib/rings.ts decodes; change both together. Little-endian:
///
/// ```text
/// header   "SSB1" · arcs u32 · names u32 · rings u32 · hole f32 · ring width f32
/// arc      start end f32 · id u32 · parent u32 · count u32 · size f32 · group u8 · ring u8
///          · kind u8 (0 file, 1 smaller items, 2 unknown, 3 folder)
///          · marks u8 (as for the treemap)                                 (28 bytes)
/// name     arc index u32 · length u16 · UTF-8 name
/// ```
pub fn encode_rings(tree: &Tree, r: &Rings) -> Vec<u8> {
    let named: Vec<usize> = (0..r.arcs.len())
        .filter(|&i| {
            let a = &r.arcs[i];
            let mid = r.hole + r.width * (f32::from(a.ring) - 0.5);
            a.kind != ArcKind::More && (a.end - a.start) * std::f32::consts::TAU * mid >= LABEL_MIN
        })
        .collect();
    let mut b =
        Vec::with_capacity(RINGS_HEADER_BYTES + r.arcs.len() * ARC_BYTES + named.len() * 24);
    b.extend_from_slice(b"SSB1");
    for n in [r.arcs.len() as u32, named.len() as u32, u32::from(r.rings)] {
        b.extend_from_slice(&n.to_le_bytes());
    }
    for v in [r.hole, r.width] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for a in &r.arcs {
        for v in [a.start, a.end] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for v in [a.id, a.parent, a.count] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&(a.size as f32).to_le_bytes());
        let kind = match a.kind {
            ArcKind::File => 0,
            ArcKind::More => 1,
            ArcKind::Unknown => 2,
            ArcKind::Folder => 3,
        };
        let marks = u8::from(a.matched) | u8::from(a.reclaimable) << 1;
        b.extend_from_slice(&[a.group, a.ring, kind, marks]);
    }
    for i in named {
        let name = tree.entry(r.arcs[i].id).map_or("", |id| tree.name(id));
        let name = &name.as_bytes()[..name.len().min(usize::from(u16::MAX))];
        b.extend_from_slice(&(i as u32).to_le_bytes());
        b.extend_from_slice(&(name.len() as u16).to_le_bytes());
        b.extend_from_slice(name);
    }
    b
}
