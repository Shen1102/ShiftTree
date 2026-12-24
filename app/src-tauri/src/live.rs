//! Live Update: while results are on screen, brings them up to date with what changed
//! (docs/adr/0011). In two steps, because ids are different in every Tree: [`look`]
//! makes the new Tree beside the one on screen, and [`show`] puts it in its place when
//! the page is ready for new ids.

use super::*;
use scan_walk::update::{Refreshed, refresh, refresh_from};
use shifttree_core::Follow;

/// A Tree that is ready to take the place of `base`.
pub(super) struct Next {
    base: Arc<Tree>,
    tree: Arc<Tree>,
    walked: Walked,
    summary: ScanSummary,
}

/// What [`look`] found.
#[derive(Debug, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(super) enum Looked {
    /// The results on screen still stand.
    Same,
    /// There are new results for [`show`].
    Ready,
    /// Not now: something else is going on.
    Later,
    /// It can't be done; only a Rescan can.
    Failed { reason: String },
}

/// The new results, in terms of what the page asked to keep.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Shown {
    pub summary: ScanSummary,
    /// The folder in view, or the nearest above it that is still there.
    pub folder: u32,
    /// The new id of each one asked for, or null if it is gone.
    pub keep: Vec<Option<u32>>,
}

/// While one of these is held, ids must keep their meaning, so nothing new is shown.
pub(super) struct Busy<'a>(&'a AtomicUsize);

impl<'a> Busy<'a> {
    pub fn new(state: &'a AppState) -> Self {
        state.busy.fetch_add(1, Ordering::SeqCst);
        Self(&state.busy)
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Looks for changes since the last time and gets the new results ready.
pub(super) fn look(state: &AppState, exe: impl FnOnce() -> Result<PathBuf, String>) -> Looked {
    *lock(&state.next) = None;
    if state.busy.load(Ordering::SeqCst) > 0 {
        return Looked::Later;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    *lock(&state.live_cancel) = Some(cancel.clone());
    let current = {
        let walked = lock(&state.walked);
        walked.clone().zip(lock(&state.tree).clone())
    };
    let Some((walked, base)) = current else {
        return Looked::Failed {
            reason: "there is no fresh scan to go on from".into(),
        };
    };
    let started = Instant::now();
    let root = PathBuf::from(&walked.path);
    let opts = scan_walk::WalkOptions {
        cancel: cancel.clone(),
        // Leave most of the computer to whatever is making the changes.
        threads: std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).max(1)),
        ..Default::default()
    };
    let found = if walked.fast {
        exe()
            .map_err(UpdateError::NeedsFullScan)
            .and_then(|exe| changes_from_admin(state, &exe, &root, &walked, &base, &cancel, false))
            .and_then(|changed| refresh_from(&base, &root, changed, &opts))
    } else {
        refresh(&base, &root, &walked.since, &opts)
    };
    match found {
        Ok(Refreshed::Same(since)) => {
            let mut now = lock(&state.walked);
            let same = is_current(state, &base);
            if let Some(w) = now.as_mut().filter(|_| same) {
                w.since = since;
            }
            Looked::Same
        }
        Ok(Refreshed::Changed(u)) => {
            let (outcome, since, folders) = finish_rescan(*u, &root, &walked);
            let mut summary = summary_of(&walked.path, &outcome, "update", started);
            summary.changed_folders = folders;
            summary.can_update = true;
            *lock(&state.next) = Some(Next {
                base,
                tree: Arc::new(outcome.tree),
                walked: Walked {
                    since,
                    skipped: outcome.skipped,
                    ..walked
                },
                summary,
            });
            Looked::Ready
        }
        Err(UpdateError::Cancelled) => Looked::Later,
        Err(UpdateError::NeedsFullScan(reason)) => Looked::Failed { reason },
    }
}

/// Puts what [`look`] made on screen, if the page still shows the results it was made
/// from (`version`) and nothing is going on that needs their ids.
pub(super) fn show(state: &AppState, version: u32, folder: u32, keep: &[u32]) -> Option<Shown> {
    let next = lock(&state.next).take()?;
    // Always in this order: `walked`, `tree`, `dupes`.
    let mut walked = lock(&state.walked);
    let mut tree = lock(&state.tree);
    let current = tree.as_ref().is_some_and(|t| Arc::ptr_eq(t, &next.base));
    // `walked` is taken while a Scan runs.
    if !current
        || walked.is_none()
        || state.version.load(Ordering::SeqCst) != version
        || state.busy.load(Ordering::SeqCst) > 0
    {
        return None;
    }
    let mut follow = Follow::new(&next.base, &next.tree);
    let folder = next.base.entry(folder).map(|f| follow.nearest(f));
    let keep = keep
        .iter()
        .map(|&i| next.base.entry(i).and_then(|e| follow.find(e)))
        .map(|e| e.map(EntryId::index))
        .collect();
    let mut dupes = lock(&state.dupes);
    if let Some((k, groups)) = dupes.as_mut()
        && std::ptr::eq(k.as_ptr(), Arc::as_ptr(&next.base))
    {
        *groups = dupes::carry(groups, &next.base, &next.tree);
        *k = Arc::downgrade(&next.tree);
    }
    let folder = folder.unwrap_or(next.tree.root()).index();
    *tree = Some(next.tree);
    *walked = Some(next.walked);
    let mut summary = next.summary;
    summary.version = state.version.fetch_add(1, Ordering::SeqCst) + 1;
    Some(Shown {
        summary,
        folder,
        keep,
    })
}

fn is_current(state: &AppState, tree: &Arc<Tree>) -> bool {
    lock(&state.tree)
        .as_ref()
        .is_some_and(|t| Arc::ptr_eq(t, tree))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Res = Result<(), Box<dyn std::error::Error>>;

    fn temp() -> Result<(tempfile::TempDir, PathBuf), Box<dyn std::error::Error>> {
        let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
        std::fs::create_dir_all(&target)?;
        let dir = tempfile::tempdir_in(target.canonicalize()?)?;
        let root = PathBuf::from(dir.path().to_string_lossy().trim_start_matches(r"\\?\"));
        for (name, size) in [("a/one", 9000), ("a/two", 9000), ("b/deep/three", 20_000)] {
            let p = root.join(name);
            std::fs::create_dir_all(p.parent().ok_or("no parent")?)?;
            std::fs::write(p, vec![7u8; size])?;
        }
        Ok((dir, root))
    }

    /// As after a Walk Scan of `root`. None (and the test is skipped) without a journal.
    fn scanned(root: &std::path::Path) -> Result<Option<AppState>, Box<dyn std::error::Error>> {
        let Some(since) = Position::now(root) else {
            eprintln!("skipped: this drive has no change journal");
            return Ok(None);
        };
        let state = AppState::default();
        let tree = scan_walk::walk(root, &Default::default())?.tree;
        set_tree(&state, Arc::new(tree));
        *lock(&state.walked) = Some(Walked {
            path: root.display().to_string(),
            since,
            skipped: Vec::new(),
            fast: false,
        });
        Ok(Some(state))
    }

    fn no_exe() -> Result<PathBuf, String> {
        Err("not needed".into())
    }

    fn id(state: &AppState, path: &str) -> Result<u32, String> {
        let tree = current_tree(state)?;
        path.split('/')
            .try_fold(tree.root(), |at, n| tree.child_named(at, n))
            .map(EntryId::index)
            .ok_or_else(|| format!("no {path}"))
    }

    fn version(state: &AppState) -> u32 {
        state.version.load(Ordering::SeqCst)
    }

    /// An antivirus may still be busy with the files just made, which can take a look or two.
    fn quiet(state: &AppState) {
        for _ in 0..5 {
            if matches!(look(state, no_exe), Looked::Same) {
                return;
            }
            show(state, version(state), 0, &[]);
        }
    }

    #[test]
    fn new_results_keep_the_folder_in_view_and_what_was_selected() -> Res {
        let (_dir, root) = temp()?;
        let Some(state) = scanned(&root)? else {
            return Ok(());
        };
        quiet(&state);
        assert!(matches!(look(&state, no_exe), Looked::Same));
        let old = version(&state);
        let (deep, one, two) = (
            id(&state, "b/deep")?,
            id(&state, "a/one")?,
            id(&state, "a/two")?,
        );
        std::fs::write(root.join("a/big"), [1u8; 90_000])?;
        std::fs::remove_file(root.join("a/two"))?;
        assert!(matches!(look(&state, no_exe), Looked::Ready));
        assert_eq!(id(&state, "a/one")?, one, "nothing is shown yet");
        let s = show(&state, old, deep, &[one, two, deep]).ok_or("not shown")?;
        assert_ne!(s.summary.version, old);
        assert_eq!(s.summary.logical, 119_000);
        assert_eq!(s.folder, id(&state, "b/deep")?);
        assert_eq!(
            s.keep,
            [
                Some(id(&state, "a/one")?),
                None,
                Some(id(&state, "b/deep")?)
            ]
        );
        assert!(tree_at(&state, old).is_err(), "old ids mean nothing now");
        assert!(tree_at(&state, s.summary.version).is_ok());

        // It goes on from there, and a folder that goes leaves the one above in view.
        std::fs::remove_dir_all(root.join("b/deep"))?;
        assert!(matches!(look(&state, no_exe), Looked::Ready));
        let s = show(&state, s.summary.version, s.folder, &[]).ok_or("not shown")?;
        assert_eq!(s.folder, id(&state, "b")?);
        assert_eq!(s.summary.logical, 99_000);
        Ok(())
    }

    #[test]
    fn nothing_is_shown_while_ids_are_in_use_or_over_other_results() -> Res {
        let (_dir, root) = temp()?;
        let Some(state) = scanned(&root)? else {
            return Ok(());
        };
        let change = |n: usize| std::fs::write(root.join("a/one"), vec![1u8; n]);
        let at = version(&state);

        change(1000)?;
        assert!(matches!(look(&state, no_exe), Looked::Ready));
        let busy = Busy::new(&state);
        assert!(show(&state, at, 0, &[]).is_none(), "a delete is running");
        assert!(matches!(look(&state, no_exe), Looked::Later));
        drop(busy);

        assert!(matches!(look(&state, no_exe), Looked::Ready));
        assert!(show(&state, at + 1, 0, &[]).is_none(), "page is elsewhere");

        // A Scan took its place, or is running.
        assert!(matches!(look(&state, no_exe), Looked::Ready));
        let other = scan_walk::walk(&root, &Default::default())?.tree;
        set_tree(&state, Arc::new(other));
        assert!(show(&state, version(&state), 0, &[]).is_none());
        change(3000)?;
        assert!(matches!(look(&state, no_exe), Looked::Ready));
        *lock(&state.walked) = None;
        assert!(show(&state, version(&state), 0, &[]).is_none());
        assert!(matches!(look(&state, no_exe), Looked::Failed { .. }));
        Ok(())
    }

    #[test]
    fn a_saved_scan_goes_on_from_when_it_was_made() -> Res {
        let (_dir, root) = temp()?;
        let Some(state) = scanned(&root)? else {
            return Ok(());
        };
        let data = tempfile::tempdir_in(root.parent().ok_or("no parent")?)?;
        let store = shifttree_core::LocalSnapshotStore::open(data.path(), Default::default())?;
        if let Some(w) = lock(&state.walked).as_mut() {
            w.skipped.push(SkippedItem {
                path: root.join("closed"),
                reason: "access denied".into(),
            });
        }
        let walked = lock(&state.walked).clone();
        save(&store, &*current_tree(&state)?, walked.as_ref())?;
        let volume = current_tree(&state)?.volume().to_owned();
        let at = store.list(&volume)?[0].taken_at;
        drop(state);
        std::fs::write(root.join("a/big"), [1u8; 90_000])?;
        std::fs::remove_file(root.join("a/two"))?;

        // As if ShiftTree had been closed and opened again.
        let state = AppState::default();
        let opened = load_saved(&store, volume.clone(), at)?;
        let kept = opened.walked.as_ref().ok_or("nothing kept")?;
        assert_eq!(kept.skipped.len(), 1);
        assert_eq!(kept.skipped[0].reason, "access denied");
        let s = show_saved(&state, opened, Instant::now());
        assert!(s.can_update);
        assert_eq!((s.mode, s.logical), ("saved", 38_000), "as it was then");
        assert!(matches!(look(&state, no_exe), Looked::Ready));
        let s = show(&state, s.version, 0, &[]).ok_or("not shown")?;
        assert_eq!((s.summary.mode, s.summary.logical), ("update", 119_000));
        let now = scan_walk::walk(&root, &Default::default())?.tree;
        let c = shifttree_core::compare(&*current_tree(&state)?, &now);
        assert!(c.changes().is_empty(), "{:?}", c.changes());

        // Without word of where to go on from, it only shows what was saved.
        save(&store, &now, None)?;
        let at = store.list(&volume)?[0].taken_at;
        let mut opened = load_saved(&store, volume, at)?;
        opened.walked = None;
        let s = show_saved(&state, opened, Instant::now());
        assert!(!s.can_update);
        assert!(matches!(look(&state, no_exe), Looked::Failed { .. }));
        Ok(())
    }

    #[test]
    fn what_is_kept_with_a_saved_scan_is_refused_when_damaged() {
        for bad in [
            &b""[..],
            b"{}",
            br#"{"format":2,"path":"D:\\","fast":false,"since":[],"skipped":[]}"#,
            br#"{"format":1,"path":"D:\\","fast":false,"since":[1,2],"skipped":[]}"#,
        ] {
            assert!(Walked::from_bytes(bad).is_none());
        }
    }

    #[test]
    fn it_never_asks_for_admin_rights_by_itself() -> Res {
        let (_dir, root) = temp()?;
        let Some(state) = scanned(&root)? else {
            return Ok(());
        };
        if let Some(w) = lock(&state.walked).as_mut() {
            w.fast = true;
        }
        // Were it to start a Scanner, the error would be about this path.
        let r = look(&state, || Ok(PathBuf::from("Z:/no/such/scanner.exe")));
        assert!(
            matches!(&r, Looked::Failed { reason } if reason.contains("admin Scanner")),
            "{r:?}"
        );
        assert!(!state.admin_declined.load(Ordering::Relaxed));
        Ok(())
    }

    #[test]
    fn duplicates_found_before_are_still_there() -> Res {
        let (_dir, root) = temp()?;
        let Some(state) = scanned(&root)? else {
            return Ok(());
        };
        let tree = current_tree(&state)?;
        let files = ["a/one", "a/two"].map(|p| id(&state, p).ok().and_then(|i| tree.entry(i)));
        *lock(&state.dupes) = Some((
            Arc::downgrade(&tree),
            vec![dupes::DupGroup {
                size: 9000,
                files: files.into_iter().flatten().collect(),
                exact: true,
            }],
        ));
        drop(tree);
        std::fs::write(root.join("b/new"), [1u8; 90_000])?;
        assert!(matches!(look(&state, no_exe), Looked::Ready));
        show(&state, version(&state), 0, &[]).ok_or("not shown")?;
        let tree = current_tree(&state)?;
        let groups = found_in(&state, &tree)?;
        assert_eq!(groups.len(), 1);
        let ids: Vec<u32> = groups[0].files.iter().map(|f| f.index()).collect();
        let mut kept = [id(&state, "a/one")?, id(&state, "a/two")?];
        kept.sort_unstable();
        assert_eq!(ids, kept);

        std::fs::write(root.join("a/two"), [1u8; 9001])?;
        assert!(matches!(look(&state, no_exe), Looked::Ready));
        show(&state, version(&state), 0, &[]).ok_or("not shown")?;
        assert!(found_in(&state, &current_tree(&state)?)?.is_empty());
        Ok(())
    }
}
