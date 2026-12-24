use shifttree_core::{EntryId, EntryKind, SizeKind, Tree, UNKNOWN};

use crate::breakdown::{Classes, Filter, each_under};
use crate::groups::{Group, group_of};
use crate::squarify::{Rect, squarify};

/// What to lay out and how small a tile may get.
#[derive(Debug, Clone)]
pub struct Options {
    pub width: f32,
    pub height: f32,
    pub by: SizeKind,
    /// Children that would get less area than this (px²) are merged into one
    /// "smaller items" tile per folder.
    pub min_area: f32,
    /// At most this many tiles; past it, more is merged.
    pub max_tiles: usize,
    /// Only files matching this are shown in colour ([`Tile::matched`]).
    pub filter: Option<Filter>,
    /// Only these Entries, and everything inside them, are shown in colour (e.g. one
    /// Cleanup Rule's Suggestions). Used when there is no `filter`.
    pub only: Option<Vec<EntryId>>,
    /// Per Entry: it is reclaimable space ([`reclaimable`]); such tiles are hatched.
    pub reclaim: Option<std::sync::Arc<[bool]>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            width: 0.0,
            height: 0.0,
            by: SizeKind::OnDisk,
            min_area: 9.0,
            max_tiles: 250_000,
            filter: None,
            only: None,
            reclaim: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileKind {
    File,
    /// The children of one folder that were too small to draw, as one tile.
    More,
    /// The `<Unknown>` Entry: used space the Scan could not attribute.
    Unknown,
}

/// One drawn rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    pub rect: Rect,
    /// Cushion surface coefficients (x linear, x squared, y linear, y squared):
    /// the shading's normal at (x, y) is (-(2·x²c·x + xc), -(2·y²c·y + yc), 1).
    pub cushion: [f32; 4],
    /// The Entry; for `More`, the folder whose small children it holds.
    pub id: u32,
    /// Index of the innermost folder box holding the tile, in [`Layout::folders`].
    pub parent: u32,
    /// For `More`: how many children it holds; otherwise 0.
    pub count: u32,
    /// The size it stands for, in the laid-out size kind.
    pub size: u64,
    /// File-type colour group ([`crate::Group`]).
    pub group: u8,
    /// 1 for children of the zoom root, 2 below them, and so on.
    pub depth: u8,
    pub kind: TileKind,
    /// It matches the filter, or there is none; for `More`, any file it covers matches.
    pub matched: bool,
    /// It is reclaimable space (drawn hatched); for `More`, everything it covers is.
    pub reclaimable: bool,
}

/// The rectangle of a folder that was laid out (its children are tiles or folders).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FolderBox {
    pub rect: Rect,
    pub id: u32,
    /// Index of the folder box holding this one, or [`NO_PARENT`] for the zoom root.
    pub parent: u32,
    pub depth: u8,
}

pub const NO_PARENT: u32 = u32::MAX;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub tiles: Vec<Tile>,
    /// The zoom root first.
    pub folders: Vec<FolderBox>,
}

/// Ridge height of the first level, and how much each deeper level keeps.
const RIDGE: f32 = 0.5;
const RIDGE_FALLOFF: f32 = 0.75;

/// Lays out `root`'s contents in a `width` × `height` view.
pub fn layout(tree: &Tree, root: EntryId, opts: &Options) -> Layout {
    if opts.width <= 0.0 || opts.height <= 0.0 {
        return Layout::default();
    }
    let marks = marks_for(tree, root, opts);
    let marks = marks.as_deref();
    let mut min_area = opts.min_area.max(0.0);
    for _ in 0..40 {
        let l = lay_out(tree, root, opts, min_area, marks);
        if l.tiles.len() <= opts.max_tiles {
            return l;
        }
        min_area = (min_area * 2.0).max(1.0);
    }
    lay_out(tree, root, opts, f32::INFINITY, marks)
}

/// Per Entry: it is shown in colour; None when everything is.
pub(crate) fn marks_for(tree: &Tree, root: EntryId, opts: &Options) -> Option<Vec<bool>> {
    match (&opts.filter, &opts.only) {
        (Some(f), _) => Some(matching(tree, root, f)),
        (None, Some(only)) => Some(chosen(tree, root, only)),
        (None, None) => None,
    }
}

/// Per Entry: it is a matching file, or a folder holding one at any depth, under `root`.
fn matching(tree: &Tree, root: EntryId, filter: &Filter) -> Vec<bool> {
    let mut marks = vec![false; tree.len()];
    let mut classes = Classes::new(tree);
    let mut shown: Vec<bool> = Vec::new();
    each_under(tree, root, |id| {
        if tree.kind(id) != EntryKind::File {
            return;
        }
        let c = classes.of(id) as usize;
        while shown.len() < classes.list.len() {
            let (g, e) = &classes.list[shown.len()];
            shown.push(filter.matches(*g, e));
        }
        if !shown[c] {
            return;
        }
        marks[id.index() as usize] = true;
        let mut cur = tree.parent(id);
        while let Some(p) = cur {
            if std::mem::replace(&mut marks[p.index() as usize], true) || p == root {
                break; // the folders above were marked already, or this is the view
            }
            cur = tree.parent(p);
        }
    });
    marks
}

/// Per Entry: it is one of `items` or inside one. Work it out once per Scan and pass it
/// as [`Options::reclaim`].
pub fn reclaimable(tree: &Tree, items: &[EntryId]) -> Vec<bool> {
    let mut marks = vec![false; tree.len()];
    for &e in items {
        if (e.index() as usize) < marks.len() && !marks[e.index() as usize] {
            each_under(tree, e, |id| marks[id.index() as usize] = true);
        }
    }
    marks
}

/// Per Entry: it is one of `only`, inside one, or a folder holding one, under `root`.
fn chosen(tree: &Tree, root: EntryId, only: &[EntryId]) -> Vec<bool> {
    let mut marks = vec![false; tree.len()];
    for &e in only {
        if e.index() as usize >= marks.len() || marks[e.index() as usize] {
            continue;
        }
        each_under(tree, e, |id| marks[id.index() as usize] = true);
        let mut cur = tree.parent(e);
        while let Some(p) = cur {
            if std::mem::replace(&mut marks[p.index() as usize], true) || p == root {
                break;
            }
            cur = tree.parent(p);
        }
    }
    marks
}

struct Work {
    folder: EntryId,
    rect: Rect,
    depth: u8,
    cushion: [f32; 4],
    parent: u32,
}

fn lay_out(
    tree: &Tree,
    root: EntryId,
    opts: &Options,
    min_area: f32,
    marks: Option<&[bool]>,
) -> Layout {
    let marked = |id: EntryId| marks.is_none_or(|m| m[id.index() as usize]);
    let reclaim = opts.reclaim.as_deref();
    let hatched =
        |id: EntryId| reclaim.is_some_and(|m| m.get(id.index() as usize).copied().unwrap_or(false));
    let mut out = Layout::default();
    let view = Rect {
        x: 0.0,
        y: 0.0,
        w: opts.width,
        h: opts.height,
    };
    let mut stack = vec![Work {
        folder: root,
        rect: view,
        depth: 0,
        cushion: ridge([0.0; 4], view, RIDGE),
        parent: NO_PARENT,
    }];
    let mut kids: Vec<(u64, EntryId)> = Vec::new();
    let mut sizes: Vec<f64> = Vec::new();
    while let Some(w) = stack.pop() {
        kids.clear();
        kids.extend(
            tree.children(w.folder)
                .map(|c| (tree.size(c, opts.by), c))
                .filter(|&(s, _)| s > 0),
        );
        if kids.is_empty() {
            continue;
        }
        if opts.by != SizeKind::OnDisk {
            // Children are stored largest first by Size on Disk only.
            kids.sort_by_key(|&(s, _)| std::cmp::Reverse(s));
        }
        let me = out.folders.len() as u32;
        out.folders.push(FolderBox {
            rect: w.rect,
            id: w.folder.index(),
            parent: w.parent,
            depth: w.depth,
        });
        let total: f64 = kids.iter().map(|&(s, _)| s as f64).sum();
        let per_unit = f64::from(w.rect.area()) / total;
        let kept = kids
            .iter()
            .position(|&(s, _)| (s as f64 * per_unit) < f64::from(min_area))
            .unwrap_or(kids.len());
        let rest = &kids[kept..];
        let rest_size: u64 = rest.iter().map(|&(s, _)| s).sum();

        sizes.clear();
        sizes.extend(kids[..kept].iter().map(|&(s, _)| s as f64));
        if !rest.is_empty() {
            sizes.push(rest_size as f64);
        }
        let rects = squarify(&sizes, w.rect);
        let depth = w.depth.saturating_add(1);
        let height = RIDGE * RIDGE_FALLOFF.powi(i32::from(depth));
        for (&(size, id), &rect) in kids[..kept].iter().zip(&rects) {
            let cushion = ridge(w.cushion, rect, height);
            if tree.kind(id) == EntryKind::Folder && tree.has_children(id) {
                stack.push(Work {
                    folder: id,
                    rect,
                    depth,
                    cushion,
                    parent: me,
                });
            } else {
                let unknown = tree.kind(id) == EntryKind::File && tree.name(id) == UNKNOWN;
                out.tiles.push(Tile {
                    rect,
                    cushion,
                    id: id.index(),
                    parent: me,
                    count: 0,
                    size,
                    group: if unknown {
                        Group::Unknown
                    } else {
                        group_of(tree.name(id))
                    } as u8,
                    depth,
                    kind: if unknown {
                        TileKind::Unknown
                    } else {
                        TileKind::File
                    },
                    matched: marked(id),
                    reclaimable: hatched(id),
                });
            }
        }
        if let Some(&rect) = rects.get(kept) {
            out.tiles.push(Tile {
                rect,
                cushion: ridge(w.cushion, rect, height),
                id: w.folder.index(),
                parent: me,
                count: rest.len() as u32,
                size: rest_size,
                // Coloured like its largest file, drawn muted.
                group: rest
                    .iter()
                    .find(|&&(_, c)| tree.kind(c) == EntryKind::File)
                    .map_or(Group::Other, |&(_, c)| group_of(tree.name(c)))
                    as u8,
                depth,
                kind: TileKind::More,
                matched: rest.iter().any(|&(_, c)| marked(c)),
                reclaimable: rest.iter().all(|&(_, c)| hatched(c)),
            });
        }
    }
    out
}

/// Adds one level of cushion ridge over `r` (van Wijk and van de Wetering, 1999).
fn ridge(mut s: [f32; 4], r: Rect, h: f32) -> [f32; 4] {
    if r.w > 0.0 {
        let (x1, x2) = (r.x, r.x + r.w);
        s[0] += 4.0 * h * (x2 + x1) / (x2 - x1);
        s[1] -= 4.0 * h / (x2 - x1);
    }
    if r.h > 0.0 {
        let (y1, y2) = (r.y, r.y + r.h);
        s[2] += 4.0 * h * (y2 + y1) / (y2 - y1);
        s[3] -= 4.0 * h / (y2 - y1);
    }
    s
}
