//! Instant Rescan in two halves, for a Tree made by a Fast Scan: the admin Scanner
//! collects what changed ([`collect`]), and the app, which has the Tree, works it in
//! ([`crate::update::apply`]). See docs/adr/0010.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use rayon::prelude::*;

use crate::journal::{FileId, Mark, Volume, names_of};
use crate::update::{Position, UpdateError, changed_folders, full, unbroken};
use crate::{Listed, WalkOptions, classify, list};

/// The new contents of every folder that changed since a [`Position`].
#[derive(Debug)]
pub struct Changed {
    /// By path inside the scanned folder ("" for that folder itself).
    pub(crate) folders: HashMap<PathBuf, Vec<Listed>>,
    /// Folders about which nothing known before counts.
    pub(crate) fresh: HashSet<FileId>,
    /// Files that changed; the listed size of any other may be out of date.
    pub(crate) touched: HashSet<FileId>,
    /// For the next time.
    pub(crate) until: Position,
}

/// Lists the folders that changed since `since`, and everything in new ones. `most`: give
/// up above this many changed folders (but never for fewer than a thousand). A changed
/// folder that can't be read is an error: leaving it out would keep old numbers silently.
pub fn collect(
    root: &Path,
    since: &Position,
    most: usize,
    opts: &WalkOptions,
) -> Result<Changed, UpdateError> {
    let volume = Volume::open(root).map_err(full)?;
    let (now, root_path) = unbroken(&volume, root, since)?;
    let mut open = since.open.clone();
    let changes = volume.changes(since.mark, now, &mut open).map_err(full)?;
    let pool = crate::pool(root, opts).map_err(full)?;
    let cancelled = || opts.cancel.load(Ordering::Relaxed);
    pool.install(|| {
        // Files say themselves how big they are now; a folder only hears of it later.
        let exact: HashMap<FileId, (u64, u64, u32)> = changes
            .files
            .par_iter()
            .filter(|_| !cancelled())
            .filter_map(|&id| Some((id, volume.measure(id)?)))
            .collect();
        let mut relinked = changes.relinked.clone();
        relinked.extend(exact.iter().filter(|(_, m)| m.2 > 1).map(|(&id, _)| id));
        let changed = changed_folders(&volume, &changes.parents, &relinked, &root_path)?;
        if changed.len() > 1000 && changed.len() > most {
            return Err(full("too much has changed"));
        }
        // With each: whether it is in a new folder, so that all inside is wanted too.
        let mut todo: Vec<(PathBuf, bool)> = changed.into_iter().map(|p| (p, false)).collect();
        let mut folders: HashMap<PathBuf, Vec<Listed>> = HashMap::new();
        let mut whole: HashSet<PathBuf> = HashSet::new();
        while !todo.is_empty() {
            let listed: Vec<(PathBuf, Vec<Listed>)> = todo
                .par_iter()
                .filter(|(p, _)| !cancelled() && !folders.contains_key(p))
                .map(|(p, _)| match list(&root.join(p)) {
                    Ok(items) => Ok((p.clone(), items)),
                    // Just deleted: the journal will say so next time.
                    Err(e) if gone(&e) => Ok((p.clone(), Vec::new())),
                    Err(e) => Err(full(format!("can't read {}: {e}", p.display()))),
                })
                .collect::<Result<_, _>>()?;
            if cancelled() {
                return Err(UpdateError::Cancelled);
            }
            folders.extend(listed);
            let mut next = Vec::new();
            for (p, inside_new) in &todo {
                for i in folders.get(p).into_iter().flatten() {
                    let new = i.file_id.is_some_and(|id| changes.fresh.contains(&id));
                    if (*inside_new || new) && classify(i.is_dir, i.attributes, i.reparse_tag).0 {
                        let path = p.join(&i.name);
                        if whole.insert(path.clone()) {
                            next.push((path, true));
                        }
                    }
                }
            }
            todo = next;
        }
        for item in folders.values_mut().flatten() {
            let cloud = classify(item.is_dir, item.attributes, item.reparse_tag).1;
            if let Some(&(logical, on_disk, _)) = item.file_id.and_then(|id| exact.get(&id))
                && !item.is_dir
                && !cloud
            {
                item.logical = logical;
                // 0 for files whose data is kept elsewhere (WOF): `list` asked for those.
                if on_disk > 0 {
                    item.on_disk = on_disk;
                }
            }
        }
        Ok(Changed {
            folders,
            fresh: changes.fresh,
            touched: changes.files,
            until: Position {
                mark: now,
                root: since.root,
                open,
            },
        })
    })
}

fn gone(e: &std::io::Error) -> bool {
    const ERROR_DELETE_PENDING: i32 = 303;
    e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(ERROR_DELETE_PENDING)
}

/// Every name of these files, by the folder it is in. (Shared with `update`.)
pub(crate) fn folders_of_names(
    volume: &Volume,
    files: &HashSet<FileId>,
    inside: impl Fn(&Path) -> Option<PathBuf> + Sync,
) -> Result<HashSet<PathBuf>, UpdateError> {
    let found: Vec<Vec<PathBuf>> = files
        .par_iter()
        .map(|&id| {
            let Some(path) = volume.path_of(id).map_err(full)? else {
                return Ok(Vec::new());
            };
            let names = names_of(&path).map_err(full)?;
            Ok(names
                .iter()
                .filter_map(|n| n.parent().and_then(&inside))
                .collect())
        })
        .collect::<Result<_, UpdateError>>()?;
    Ok(found.into_iter().flatten().collect())
}

const IS_DIR: u8 = 1;
const CHANGED: u8 = 2;
const HAS_ID: u8 = 4;

impl Position {
    /// For the trip to the Scanner and back: journal u64 · next i64 · folder's id u64×2 ·
    /// open files u32 · per file: its id and its folder's, u64×2 each.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(36 + self.open.len() * 32);
        b.extend_from_slice(&self.mark.journal.to_le_bytes());
        b.extend_from_slice(&self.mark.next.to_le_bytes());
        put_id(&mut b, self.root);
        b.extend_from_slice(&(self.open.len() as u32).to_le_bytes());
        for (&file, &folder) in &self.open {
            put_id(&mut b, file);
            put_id(&mut b, folder);
        }
        b
    }

    /// None if the bytes are damaged.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader(bytes);
        let p = Self::read(&mut r)?;
        r.0.is_empty().then_some(p)
    }

    fn read(r: &mut Reader) -> Option<Self> {
        let mark = Mark {
            journal: r.u64()?,
            next: r.u64()? as i64,
        };
        let root = r.id()?;
        let mut open = HashMap::new();
        for _ in 0..r.u32()? {
            open.insert(r.id()?, r.id()?);
        }
        Some(Self { mark, root, open })
    }
}

fn put_id(b: &mut Vec<u8>, id: FileId) {
    b.extend_from_slice(&id.0.to_le_bytes());
    b.extend_from_slice(&id.1.to_le_bytes());
}

impl Changed {
    /// How many folders were read.
    pub fn len(&self) -> usize {
        self.folders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    /// For the trip from the Scanner to the app. Little-endian: position ·
    /// folders u32 · per folder: path · items u32 · per item: name · flags u8 · logical
    /// u64 · on disk u64 · attributes u32 · reparse tag u32 · id u64×2 · modified u32.
    /// Names and paths are a u32 count and that many UTF-16 units.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        let text = |b: &mut Vec<u8>, s: &std::ffi::OsStr| {
            let units: Vec<u16> = s.encode_wide().collect();
            b.extend_from_slice(&(units.len() as u32).to_le_bytes());
            b.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        };
        b.extend_from_slice(&self.until.to_bytes());
        b.extend_from_slice(&(self.folders.len() as u32).to_le_bytes());
        for (path, items) in &self.folders {
            text(&mut b, path.as_os_str());
            b.extend_from_slice(&(items.len() as u32).to_le_bytes());
            for i in items {
                text(&mut b, &i.name);
                let set = if i.is_dir { &self.fresh } else { &self.touched };
                let changed = i.file_id.is_some_and(|id| set.contains(&id));
                b.push(
                    (u8::from(i.is_dir) * IS_DIR)
                        | (u8::from(changed) * CHANGED)
                        | (u8::from(i.file_id.is_some()) * HAS_ID),
                );
                b.extend_from_slice(&i.logical.to_le_bytes());
                b.extend_from_slice(&i.on_disk.to_le_bytes());
                b.extend_from_slice(&i.attributes.to_le_bytes());
                b.extend_from_slice(&i.reparse_tag.to_le_bytes());
                put_id(&mut b, i.file_id.unwrap_or_default());
                b.extend_from_slice(&i.modified.to_le_bytes());
            }
        }
        b
    }

    /// None if the bytes are damaged.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader(bytes);
        let mut all = Self {
            until: Position::read(&mut r)?,
            folders: HashMap::new(),
            fresh: HashSet::new(),
            touched: HashSet::new(),
        };
        for _ in 0..r.u32()? {
            let path = PathBuf::from(r.text()?);
            let count = r.u32()?;
            let mut items = Vec::new();
            for _ in 0..count {
                let name = r.text()?;
                let [flags] = r.take()?;
                let (logical, on_disk) = (r.u64()?, r.u64()?);
                let (attributes, reparse_tag) = (r.u32()?, r.u32()?);
                let id = r.id()?;
                let is_dir = flags & IS_DIR != 0;
                if flags & CHANGED != 0 {
                    let set = if is_dir {
                        &mut all.fresh
                    } else {
                        &mut all.touched
                    };
                    set.insert(id);
                }
                items.push(Listed {
                    name,
                    is_dir,
                    logical,
                    on_disk,
                    attributes,
                    reparse_tag,
                    file_id: (flags & HAS_ID != 0).then_some(id),
                    modified: r.u32()?,
                    settled: false,
                });
            }
            all.folders.insert(path, items);
        }
        r.0.is_empty().then_some(all)
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }
    fn id(&mut self) -> Option<FileId> {
        Some((self.u64()?, self.u64()?))
    }
    fn text(&mut self) -> Option<OsString> {
        let bytes = (self.u32()? as usize).checked_mul(2)?;
        let (text, rest) = self.0.split_at_checked(bytes)?;
        self.0 = rest;
        let units: Vec<u16> = text
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        Some(OsString::from_wide(&units))
    }
}
