use std::collections::HashMap;
use std::ffi::OsString;

use crate::{EntryId, Tree};

/// Finds the Entries of one Tree in a later one of the same place, by path: ids are
/// different in every Tree.
pub struct Follow<'a> {
    old: &'a Tree,
    new: &'a Tree,
    folders: HashMap<EntryId, Option<EntryId>>,
    names: HashMap<EntryId, HashMap<OsString, EntryId>>,
}

impl<'a> Follow<'a> {
    pub fn new(old: &'a Tree, new: &'a Tree) -> Self {
        Self {
            old,
            new,
            folders: HashMap::from([(old.root(), Some(new.root()))]),
            names: HashMap::new(),
        }
    }

    /// The Entry with the same path and kind, if there still is one.
    pub fn find(&mut self, id: EntryId) -> Option<EntryId> {
        // Up to a folder already looked for, then down again.
        let mut chain = vec![id];
        let mut at = id;
        while !self.folders.contains_key(&at) {
            at = self.old.parent(at)?;
            chain.push(at);
        }
        let mut found = self.folders[&at];
        for &id in chain.iter().rev().skip(1) {
            found = found.and_then(|folder| {
                let new = self.new;
                let names = self
                    .names
                    .entry(folder)
                    .or_insert_with(|| new.children(folder).map(|c| (new.os_name(c), c)).collect());
                names
                    .get(&self.old.os_name(id))
                    .copied()
                    .filter(|&c| new.kind(c) == self.old.kind(id))
            });
            if self.old.has_children(id) {
                self.folders.insert(id, found);
            }
        }
        found
    }

    /// Like [`Self::find`], or else the nearest folder above it that is still there.
    pub fn nearest(&mut self, id: EntryId) -> EntryId {
        let mut at = Some(id);
        while let Some(id) = at {
            if let Some(found) = self.find(id) {
                return found;
            }
            at = self.old.parent(id);
        }
        self.new.root()
    }
}
