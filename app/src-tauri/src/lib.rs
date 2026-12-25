//! The ShiftTree app: Tauri commands over the Rust core. The UI only renders what
//! these return (docs/adr/0002).

mod drives;
mod live;
mod saved;
mod view;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Instant;

use scan_walk::RowKind;
use scan_walk::collect::Changed;
use scan_walk::update::{Position, UpdateError};
use serde::{Deserialize, Serialize};
use shifttree_core::{EntryId, SizeKind, Tree};
use shifttree_scan::client::{Launch, Outcome, ScanError, Scanner, Update};
use shifttree_scan::protocol::{Mode, SkippedItem};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

/// The most recent Tree, the cancel switch of a Scan in progress, and the admin
/// Scanner, kept for the whole app session so UAC asks only once (docs/adr/0003).
#[derive(Default)]
struct AppState {
    tree: Mutex<Option<Arc<Tree>>>,
    /// Goes up whenever `tree` is replaced. Ids are only good for one Tree, so whatever
    /// deletes says which one its ids are from ([`tree_at`]).
    version: AtomicU32,
    /// The next Tree, made by a Live Update and not shown yet.
    next: Mutex<Option<live::Next>>,
    /// How many deletes and duplicate searches are running ([`live::Busy`]).
    busy: AtomicUsize,
    /// The cancel switch of a Live Update.
    live_cancel: Mutex<Option<Arc<AtomicBool>>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    /// Held for the length of each Fast Scan, so a second one waits rather than
    /// asking UAC again.
    admin: Arc<Mutex<Option<Scanner>>>,
    /// The user said no to UAC; don't ask again until the app restarts.
    admin_declined: Arc<AtomicBool>,
    /// Set while the current Tree is from a Walk Scan that can be brought up to date.
    walked: Mutex<Option<Walked>>,
    /// The Cleanup Rules and Protected Paths, looked up once.
    /// Looked up again at the start of each Scan, so edits to `rules.toml` count.
    rules: Mutex<Option<Rules>>,
    /// The saved Scans in the data folder.
    store: Mutex<Option<Arc<shifttree_core::LocalSnapshotStore>>>,
    /// The Suggestions for the Tree they were made from. A `Weak` keeps that Tree's
    /// address from being reused by a later one, without keeping its memory.
    suggestions: ForTree<Found>,
    /// Per Entry of that Tree: reclaimable space, hatched in the treemap.
    reclaim: ForTree<Arc<[bool]>>,
    /// The last duplicates found, for the Tree they were found in.
    dupes: ForTree<Vec<dupes::DupGroup>>,
    /// Fingerprints from earlier duplicate searches, loaded at the first one.
    fingerprints: OnceLock<dupes::Fingerprints>,
    /// The cancel switch of a duplicate search in progress.
    dupes_cancel: Mutex<Option<Arc<AtomicBool>>>,
    /// The cancel switch of a delete in progress.
    delete_cancel: Mutex<Option<Arc<AtomicBool>>>,
}

/// What an Instant Rescan of the current Tree needs (docs/adr/0010).
#[derive(Clone)]
struct Walked {
    path: String,
    since: Position,
    /// Folders that could not be read, with why.
    skipped: Vec<SkippedItem>,
    /// The Tree began as a Fast Scan: only the admin Scanner can see all that changed.
    fast: bool,
}

/// [`Walked`], as kept with a saved Scan (docs/adr/0012).
#[derive(Serialize, Deserialize)]
struct SavedWalked {
    /// Another number: written by a version that kept something else.
    format: u32,
    path: String,
    fast: bool,
    since: Vec<u8>,
    skipped: Vec<(PathBuf, String)>,
}

impl Walked {
    const FORMAT: u32 = 1;

    /// None if it can't be written down (a path that is not valid Unicode).
    fn to_bytes(&self) -> Option<Vec<u8>> {
        let skipped = self.skipped.iter();
        serde_json::to_vec(&SavedWalked {
            format: Self::FORMAT,
            path: self.path.clone(),
            fast: self.fast,
            since: self.since.to_bytes(),
            skipped: skipped
                .map(|s| (s.path.clone(), s.reason.clone()))
                .collect(),
        })
        .ok()
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let s: SavedWalked = serde_json::from_slice(bytes).ok()?;
        (s.format == Self::FORMAT).then_some(())?;
        let skipped = s.skipped.into_iter();
        Some(Self {
            path: s.path,
            since: Position::from_bytes(&s.since)?,
            skipped: skipped
                .map(|(path, reason)| SkippedItem { path, reason })
                .collect(),
            fast: s.fast,
        })
    }
}

type Found = Arc<Vec<rules::Suggestion>>;
/// Something worked out for one Tree, kept until the next.
type ForTree<T> = Mutex<Option<(Weak<Tree>, T)>>;

/// The Cleanup Rules, this computer's Protected Paths, and what was wrong with the
/// user's `rules.toml`, if anything.
struct RulesNow {
    rules: rules::RuleSet,
    protected: rules::Protected,
    error: Option<String>,
}
type Rules = Arc<RulesNow>;

/// The built-in Cleanup Rules plus the user's own from `rules.toml` in the data folder
/// (docs/cleanup-rules.md), and the Protected Paths, which include the data folder.
fn rules_of(state: &AppState) -> Rules {
    let mut slot = lock(&state.rules);
    if let Some(r) = slot.as_ref() {
        return r.clone();
    }
    let data = saved::data_dir();
    #[cfg(windows)]
    let (vars, places) = (
        rules::Vars::of_this_computer(),
        rules::Places::of_this_computer(vec![(data.clone(), "ShiftTree's data folder".into())]),
    );
    #[cfg(not(windows))]
    let (vars, places) = (rules::Vars::default(), rules::Places::default());
    let builtin = rules::RuleSet::builtin(&vars);
    let (rules, error) = match std::fs::read_to_string(data.join("rules.toml")) {
        Ok(text) => {
            let (r, e) = builtin.with_user_text(&text, &vars);
            (r, e.map(|e| format!("Your rules.toml was not used: {e}")))
        }
        Err(_) => (builtin, None),
    };
    let r = Arc::new(RulesNow {
        rules,
        protected: rules::Protected::new(&places),
        error,
    });
    *slot = Some(r.clone());
    r
}

/// The Snapshot store in the data folder, opened on first use.
fn store_of(state: &AppState) -> Result<Arc<shifttree_core::LocalSnapshotStore>, String> {
    let mut slot = lock(&state.store);
    if let Some(s) = slot.as_ref() {
        return Ok(s.clone());
    }
    let s = Arc::new(saved::open_store().map_err(|e| format!("Saved scans can't be kept: {e}"))?);
    *slot = Some(s.clone());
    Ok(s)
}

/// The Suggestions for `tree`, worked out once per Scan.
fn suggestions_for(state: &AppState, tree: &Arc<Tree>) -> Arc<Vec<rules::Suggestion>> {
    if let Some((k, s)) = lock(&state.suggestions).as_ref()
        && std::ptr::eq(k.as_ptr(), Arc::as_ptr(tree))
    {
        return s.clone();
    }
    let r = rules_of(state);
    let mut found = rules::suggest(tree, &r.rules, &r.protected);
    #[cfg(windows)]
    {
        // Looked up each time: programs come and go while ShiftTree is open.
        let installed = rules::Installed::of_this_computer();
        let now = u32::try_from(saved::now()).unwrap_or(u32::MAX);
        let left = rules::leftovers(tree, &r.rules, &r.protected, &installed, &found, now);
        found.extend(left);
    }
    let s = Arc::new(found);
    *lock(&state.suggestions) = Some((Arc::downgrade(tree), s.clone()));
    s
}

/// Which Entries of `tree` ShiftTree could free: its Safe and Caution Suggestions
/// (not those for a tool, not Don't Touch) and everything inside them.
fn reclaim_for(state: &AppState, tree: &Arc<Tree>) -> Arc<[bool]> {
    if let Some((k, m)) = lock(&state.reclaim).as_ref()
        && std::ptr::eq(k.as_ptr(), Arc::as_ptr(tree))
    {
        return m.clone();
    }
    let items: Vec<EntryId> = suggestions_for(state, tree)
        .iter()
        .filter(|s| s.command.is_none() && s.risk != rules::Risk::DontTouch)
        .map(|s| s.entry)
        .collect();
    let m: Arc<[bool]> = treemap::reclaimable(tree, &items).into();
    *lock(&state.reclaim) = Some((Arc::downgrade(tree), m.clone()));
    m
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// One row of the live preview (docs/adr: Walk Scan only).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewRow {
    name: String,
    /// `folder`, `loose` (files directly in the scanned folder) or `other`.
    kind: &'static str,
    on_disk: u64,
    logical: u64,
    files: u64,
    done: bool,
}

/// How often the Walk Scan's live preview is refreshed.
const PREVIEW_MS: u32 = 1000;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    entries: u64,
    elapsed_ms: u64,
    /// What `entries` counts up to (Fast Scan); 0 when unknown.
    total: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanSummary {
    /// Which Tree the ids are from (`AppState::version`).
    version: u32,
    /// What changes from now on can be found, for a Live Update.
    can_update: bool,
    root_id: u32,
    path: String,
    entries: usize,
    files: u64,
    on_disk: u64,
    logical: u64,
    /// Folders that could not be read, at most `MAX_SKIPPED_SHOWN`.
    skipped: Vec<SkippedFolder>,
    /// Something in the Scan could not be counted (the root is Incomplete).
    incomplete: bool,
    /// The drive's size and free space, when a whole drive was scanned.
    drive_total: Option<u64>,
    drive_free: Option<u64>,
    skipped_total: usize,
    elapsed_ms: u64,
    /// `fast` (read the MFT), `walk` (listed every folder), `update` (listed only the
    /// folders that changed) or `saved` (opened from a saved Scan).
    mode: &'static str,
    /// Folders an `update` listed again.
    changed_folders: usize,
    /// Why a Fast Scan was not used, when one was wanted.
    note: Option<String>,
    /// MFT records a Fast Scan had to skip.
    damaged_records: u64,
    /// When the Scan was made, if it was opened from a saved one (Unix seconds).
    saved_at: Option<u64>,
}

#[derive(Serialize)]
struct SkippedFolder {
    path: String,
    /// e.g. "access denied".
    reason: String,
}

const MAX_SKIPPED_SHOWN: usize = 50;

#[tauri::command]
fn drives() -> Vec<drives::Drive> {
    drives::list()
}

#[tauri::command]
async fn scan(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    full: bool,
) -> Result<ScanSummary, String> {
    let app2 = app.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    if let Some(previous) = lock(&state.cancel).replace(cancel.clone()) {
        previous.store(true, Ordering::Relaxed);
    }
    if let Some(live) = lock(&state.live_cancel).as_ref() {
        live.store(true, Ordering::Relaxed);
    }
    let started = Instant::now();
    // Each Scan picks up edits to rules.toml.
    *lock(&state.rules) = None;
    let exe = scanner_exe()?;
    let root = PathBuf::from(&path);

    // Whole NTFS drives in this computer get a Fast Scan from the admin Scanner (docs/adr/0004);
    // everything else, and any Fast Scan that can't run, gets a Walk Scan.
    let wants_fast = drives::is_drive_root(&path)
        && drives::file_system(&path).as_deref() == Some("NTFS")
        && !scan_walk::sys::is_remote(&root);
    let admin = state.admin.clone();
    let declined = state.admin_declined.clone();
    // The current Tree, if it was scanned from the same place: an Instant Rescan reads
    // only what changed since. If that can't be done, a normal Scan follows.
    let last = lock(&state.walked)
        .take()
        .filter(|w| !full && w.path == path)
        .zip(lock(&state.tree).clone());
    let scanned = path.clone();

    // Scans run in a separate Scanner process (docs/adr/0003): if one crashes,
    // this window keeps working and keeps the last good Scan.
    let result = tauri::async_runtime::spawn_blocking(move || {
        let progress = |u: Update| match u {
            Update::Progress(p) => {
                let _ = app.emit(
                    "scan-progress",
                    Progress {
                        entries: p.entries,
                        elapsed_ms: p.elapsed_ms,
                        total: p.total,
                    },
                );
            }
            Update::Preview(rows) => {
                let rows: Vec<PreviewRow> = rows
                    .into_iter()
                    .map(|r| PreviewRow {
                        name: r.name,
                        kind: match r.kind {
                            RowKind::Folder => "folder",
                            RowKind::LooseFiles => "loose",
                            RowKind::Other => "other",
                        },
                        on_disk: r.on_disk,
                        logical: r.logical,
                        files: r.files,
                        done: r.done,
                    })
                    .collect();
                let _ = app.emit("scan-preview", rows);
            }
        };
        let mut note = None;
        if let Some((walked, tree)) = last {
            let updated = if walked.fast {
                let state = app.state::<AppState>();
                changes_from_admin(&state, &exe, &root, &walked, &tree, &cancel, true).and_then(
                    |changed| instant_rescan(&tree, &root, &walked, &cancel, Some(changed)),
                )
            } else {
                instant_rescan(&tree, &root, &walked, &cancel, None)
            };
            match updated {
                Ok((r, since, folders)) => {
                    return Ok(Ran {
                        result: r,
                        mode: "update",
                        note: None,
                        since: Some(since),
                        fast: walked.fast,
                        folders,
                    });
                }
                Err(UpdateError::Cancelled) => return Err(ScanError::Cancelled),
                Err(UpdateError::NeedsFullScan(_)) => {}
            }
        }
        if wants_fast {
            // It reads the disk itself, where the latest changes may not have arrived yet:
            // the next Instant Rescan looks at those again.
            let since = Position::earlier(&root, FAST_OVERLAP_SECONDS);
            let r = with_admin(&exe, &admin, &declined, &cancel, true, |s| {
                s.scan(&root, Mode::Fast, 0, 0, &cancel, progress)
            });
            match r {
                Ok(r) => {
                    // With damaged records the Tree has gaps the journal says nothing about.
                    let since = since.filter(|_| r.damaged_records == 0);
                    return Ok(Ran {
                        result: r,
                        mode: "fast",
                        note: None,
                        since,
                        fast: true,
                        folders: 0,
                    });
                }
                Err(ScanError::Cancelled) => return Err(ScanError::Cancelled),
                Err(e) => note = Some(fallback_note(&e)),
            }
        }
        let since = Position::now(&root);
        let mut scanner = Scanner::start(&exe, Launch::Normal)?;
        Ok(Ran {
            result: scanner.scan(&root, Mode::Walk, 0, PREVIEW_MS, &cancel, progress)?,
            mode: "walk",
            note,
            since,
            fast: false,
            folders: 0,
        })
    })
    .await;
    let ran = match result {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return Err(e.to_string()),
        Err(e) => return Err(format!("The scan stopped unexpectedly: {e}")),
    };
    let result = ran.result;
    let mut summary = summary_of(&path, &result, ran.mode, started);
    summary.changed_folders = ran.folders;
    summary.note = ran.note;
    summary.can_update = ran.since.is_some();
    let t = Arc::new(result.tree);
    summary.version = set_tree(&state, t.clone());
    let walked = ran.since.map(|since| Walked {
        path: scanned,
        since,
        skipped: result.skipped,
        fast: ran.fast,
    });
    *lock(&state.walked) = walked.clone();
    match store_of(&state) {
        Ok(store) => {
            std::thread::spawn(move || save_and_compare(&app2, &store, &t, walked));
        }
        Err(e) => {
            let _ = app2.emit(
                "scan-saved",
                Saved {
                    ok: false,
                    message: e,
                },
            );
        }
    }
    Ok(summary)
}

/// What the page shows about a Scan as a whole.
fn summary_of(path: &str, result: &Outcome, mode: &'static str, started: Instant) -> ScanSummary {
    let t = &result.tree;
    let root = t.root();
    let drive = drives::is_drive_root(path)
        .then(|| {
            let letter = path.get(..2)?.to_ascii_uppercase();
            drives::list().into_iter().find(|d| {
                d.path
                    .get(..2)
                    .is_some_and(|p| p.eq_ignore_ascii_case(&letter))
            })
        })
        .flatten();
    ScanSummary {
        version: 0,
        can_update: false,
        root_id: root.index(),
        path: path.to_owned(),
        entries: t.len(),
        files: t.file_count(root),
        on_disk: t.size(root, SizeKind::OnDisk),
        logical: t.size(root, SizeKind::Logical),
        skipped: result
            .skipped
            .iter()
            .take(MAX_SKIPPED_SHOWN)
            .map(|s| SkippedFolder {
                path: s.path.display().to_string(),
                reason: s.reason.clone(),
            })
            .collect(),
        incomplete: t.is_incomplete(root),
        drive_total: drive.as_ref().map(|d| d.total),
        drive_free: drive.as_ref().map(|d| d.free),
        skipped_total: result.skipped_total as usize,
        elapsed_ms: started.elapsed().as_millis() as u64,
        mode,
        changed_folders: 0,
        note: None,
        damaged_records: result.damaged_records,
        saved_at: None,
    }
}

/// Puts `tree` in place of the current one; the result is its version.
fn set_tree(state: &AppState, tree: Arc<Tree>) -> u32 {
    *lock(&state.next) = None;
    let mut current = lock(&state.tree);
    *current = Some(tree);
    state.version.fetch_add(1, Ordering::SeqCst) + 1
}

/// The current Tree, if it is still the one the page has ids of.
fn tree_at(state: &AppState, version: u32) -> Result<Arc<Tree>, String> {
    let tree = lock(&state.tree);
    if state.version.load(Ordering::SeqCst) != version {
        return Err("The results were just updated; please choose again".into());
    }
    tree.clone()
        .ok_or_else(|| "Nothing has been scanned yet".into())
}

/// How a Scan went.
struct Ran {
    result: Outcome,
    mode: &'static str,
    note: Option<String>,
    /// For the next Instant Rescan, where one is possible.
    since: Option<Position>,
    /// See `Walked::fast`.
    fast: bool,
    /// Folders an Instant Rescan listed again.
    folders: usize,
}

/// Brings `tree` up to date from what changed since it was scanned. Runs in the app, not
/// the Scanner: handing the Tree over both ways would take longer than the work itself.
/// `changed` is what the admin Scanner found, for a Tree that began as a Fast Scan.
fn instant_rescan(
    tree: &Tree,
    root: &std::path::Path,
    walked: &Walked,
    cancel: &Arc<AtomicBool>,
    changed: Option<Changed>,
) -> Result<(Outcome, Position, usize), UpdateError> {
    let opts = scan_walk::WalkOptions {
        cancel: cancel.clone(),
        ..Default::default()
    };
    let u = match changed {
        Some(changed) => scan_walk::update::apply(tree, root, changed, &opts)?,
        None => scan_walk::update::update(tree, root, &walked.since, &opts)?,
    };
    Ok(finish_rescan(u, root, walked))
}

/// Adds what only the app knows: earlier Unreadable Folders, and the drive's used space.
fn finish_rescan(
    u: scan_walk::update::Updated,
    root: &std::path::Path,
    walked: &Walked,
) -> (Outcome, Position, usize) {
    let mut t = u.tree;
    let fresh = u.skipped.into_iter().map(|s| SkippedItem {
        path: s.path,
        reason: shifttree_scan::reason_text(&s.reason),
    });
    let mut skipped: Vec<SkippedItem> = fresh.collect();
    // Those from before that are still there and still can't be read.
    for s in &walked.skipped {
        let still = view::find(&t, &s.path.to_string_lossy());
        if still.is_some_and(|e| t.is_unreadable(e)) && skipped.iter().all(|n| n.path != s.path) {
            skipped.push(s.clone());
        }
    }
    let unreadable = (0..t.len() as u32)
        .filter_map(|i| t.entry(i))
        .filter(|&e| t.is_unreadable(e))
        .count();
    if drives::is_drive_root(&walked.path)
        && let Some(used) = scan_walk::sys::used_space(root)
    {
        t.add_unknown(used);
    }
    let outcome = Outcome {
        tree: t,
        skipped,
        skipped_total: unreadable as u64,
        damaged_records: 0,
    };
    (outcome, u.position, u.folders)
}

/// Asks the admin Scanner what changed since `tree` was made by a Fast Scan. With
/// `may_start`, one is started if there is none, which asks for admin rights.
fn changes_from_admin(
    state: &AppState,
    exe: &std::path::Path,
    root: &std::path::Path,
    walked: &Walked,
    tree: &Tree,
    cancel: &AtomicBool,
    may_start: bool,
) -> Result<Changed, UpdateError> {
    let (admin, declined) = (&state.admin, &state.admin_declined);
    with_admin(exe, admin, declined, cancel, may_start, |s| {
        s.changes(root, &walked.since, tree.len() / 20, cancel)
    })
    .map_err(|e| match e {
        ScanError::Cancelled => UpdateError::Cancelled,
        e => UpdateError::NeedsFullScan(e.to_string()),
    })
}

/// Whether a Scan was saved, for a quiet line on the page.
#[derive(Clone, Serialize)]
struct Saved {
    ok: bool,
    message: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChangeRow {
    path: String,
    /// "grew", "shrank", "added" or "removed".
    status: &'static str,
    old: u64,
    new: u64,
}

/// What changed since the last saved Scan of the same place.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Changes {
    /// When the earlier Scan was made (Unix seconds).
    since: u64,
    before: u64,
    after: u64,
    /// The biggest notable changes (`Comparison::notable`).
    top: Vec<ChangeRow>,
    /// How many notable changes there were in all.
    count: usize,
}

/// At most this many changes are listed.
const CHANGES_SHOWN: usize = 50;

/// Saves a Scan, with what an Instant Rescan needs to go on from it later.
fn save(
    store: &shifttree_core::LocalSnapshotStore,
    t: &Tree,
    walked: Option<&Walked>,
) -> Result<(), shifttree_core::SnapshotError> {
    let info = store.save_tree(t, saved::now())?;
    if let Some(note) = walked.and_then(Walked::to_bytes) {
        // Without it, the next Rescan is a full one.
        let _ = store.set_note(&info, &note);
    }
    Ok(())
}

/// Saves the Scan just made, then compares it with the last saved one of the same
/// place (in the background: the results are already on screen).
fn save_and_compare(
    app: &AppHandle,
    store: &shifttree_core::LocalSnapshotStore,
    t: &Tree,
    walked: Option<Walked>,
) {
    let previous = store
        .list(t.volume())
        .ok()
        .and_then(|l| l.into_iter().next());
    let saved = match save(store, t, walked.as_ref()) {
        Ok(()) => Saved {
            ok: true,
            message: "Saved".into(),
        },
        Err(shifttree_core::SnapshotError::NoRoom { free }) => Saved {
            ok: false,
            message: format!(
                "This scan wasn't saved: its drive has {:.1} GB free and ShiftTree leaves at least {} GB. Choose where scans are kept on the start screen.",
                free as f64 / f64::from(1u32 << 30),
                saved::KEEP_FREE >> 30
            ),
        },
        Err(e) => Saved {
            ok: false,
            message: format!("This scan wasn't saved: {e}"),
        },
    };
    let _ = app.emit("scan-saved", saved);
    let Some(previous) = previous else { return };
    let Ok(old) = store.load(&previous) else {
        return;
    };
    let c = shifttree_core::compare(&old.tree, t);
    let notable: Vec<_> = c.notable().collect();
    let _ = app.emit(
        "scan-changes",
        Changes {
            since: previous.taken_at,
            before: old.tree.size(old.tree.root(), SizeKind::OnDisk),
            after: t.size(t.root(), SizeKind::OnDisk),
            count: notable.len(),
            top: notable
                .iter()
                .take(CHANGES_SHOWN)
                .map(|ch| ChangeRow {
                    path: ch.path.clone(),
                    status: match ch.status {
                        shifttree_core::ChangeStatus::Grew => "grew",
                        shifttree_core::ChangeStatus::Shrank => "shrank",
                        shifttree_core::ChangeStatus::Added => "added",
                        shifttree_core::ChangeStatus::Removed => "removed",
                    },
                    old: ch.old,
                    new: ch.new,
                })
                .collect(),
        },
    );
}

/// One saved Scan, for the start screen.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SavedScan {
    path: String,
    taken_at: u64,
    bytes: u64,
    pinned: bool,
}

/// The newest saved Scan of each place, newest first (at most 8).
#[tauri::command]
fn recent_scans(state: State<'_, AppState>) -> Result<Vec<SavedScan>, String> {
    let store = store_of(&state)?;
    let mut out: Vec<SavedScan> = Vec::new();
    for i in store.list_all().map_err(|e| e.to_string())? {
        if out.len() < 8 && !out.iter().any(|s| s.path.eq_ignore_ascii_case(&i.volume)) {
            out.push(SavedScan {
                path: i.volume,
                taken_at: i.taken_at,
                bytes: i.bytes,
                pinned: i.pinned,
            });
        }
    }
    Ok(out)
}

/// Opens a saved Scan in place of the current one.
#[tauri::command]
async fn open_saved(
    state: State<'_, AppState>,
    path: String,
    taken_at: u64,
) -> Result<ScanSummary, String> {
    let store = store_of(&state)?;
    let started = Instant::now();
    let opened = tauri::async_runtime::spawn_blocking(move || load_saved(&store, path, taken_at))
        .await
        .map_err(|e| e.to_string())??;
    Ok(show_saved(&state, opened, started))
}

/// A saved Scan as it was read.
struct Opened {
    path: String,
    snap: shifttree_core::Snapshot,
    /// If changes since then can be followed.
    walked: Option<Walked>,
}

fn load_saved(
    store: &shifttree_core::LocalSnapshotStore,
    path: String,
    taken_at: u64,
) -> Result<Opened, String> {
    let info = store
        .list(&path)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|i| i.taken_at == taken_at)
        .ok_or("That saved scan is no longer there")?;
    let snap = store
        .load(&info)
        .map_err(|e| format!("That saved scan can't be opened: {e}"))?;
    let path = if drives::is_drive_root(&format!("{path}\\")) {
        format!("{path}\\")
    } else {
        path
    };
    let walked = store
        .note(&info)
        .and_then(|b| Walked::from_bytes(&b))
        .filter(|w| w.path.eq_ignore_ascii_case(&path));
    Ok(Opened { path, snap, walked })
}

/// Puts a saved Scan on screen.
fn show_saved(state: &AppState, opened: Opened, started: Instant) -> ScanSummary {
    let t = opened.snap.tree;
    let root = t.root();
    let mut summary = ScanSummary {
        version: 0,
        can_update: opened.walked.is_some(),
        root_id: root.index(),
        path: opened.path,
        entries: t.len(),
        files: t.file_count(root),
        on_disk: t.size(root, SizeKind::OnDisk),
        logical: t.size(root, SizeKind::Logical),
        skipped: Vec::new(),
        incomplete: t.is_incomplete(root),
        drive_total: None,
        drive_free: None,
        skipped_total: 0,
        elapsed_ms: started.elapsed().as_millis() as u64,
        mode: "saved",
        changed_folders: 0,
        note: None,
        damaged_records: 0,
        saved_at: Some(opened.snap.taken_at),
    };
    // Never the one with the other's Tree.
    *lock(&state.walked) = None;
    summary.version = set_tree(state, Arc::new(t));
    *lock(&state.walked) = opened.walked.map(|w| Walked {
        path: summary.path.clone(),
        ..w
    });
    summary
}

/// The data folder, its drive's free space, and the least kept free there.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DataFolder {
    path: String,
    is_default: bool,
    free: Option<u64>,
    keep_free: u64,
}

#[tauri::command]
fn data_folder() -> DataFolder {
    let path = saved::data_dir();
    let _ = std::fs::create_dir_all(&path);
    DataFolder {
        free: recycle::drive_free(&path).map(|(_, f)| f),
        is_default: path == saved::default_dir(),
        path: path.display().to_string(),
        keep_free: saved::KEEP_FREE,
    }
}

/// Keeps saved Scans and `rules.toml` in `path` from now on (null: the default).
#[tauri::command]
fn set_data_folder(state: State<'_, AppState>, path: Option<String>) -> Result<DataFolder, String> {
    saved::set_data_dir(path.as_deref().map(std::path::Path::new)).map_err(|e| e.to_string())?;
    *lock(&state.store) = None;
    *lock(&state.rules) = None;
    Ok(data_folder())
}

/// How far before a Fast Scan the next Instant Rescan starts reading the change journal.
const FAST_OVERLAP_SECONDS: u64 = 120;

/// Asks something of the admin Scanner, started (one UAC prompt) on first use if
/// `may_start`.
fn with_admin<T>(
    exe: &std::path::Path,
    admin: &Mutex<Option<Scanner>>,
    declined: &AtomicBool,
    cancel: &AtomicBool,
    may_start: bool,
    ask: impl FnOnce(&mut Scanner) -> Result<T, ScanError>,
) -> Result<T, ScanError> {
    let mut slot = lock(admin);
    if cancel.load(Ordering::Relaxed) {
        return Err(ScanError::Cancelled); // a newer Scan replaced this one while it waited
    }
    if slot.as_ref().is_some_and(|s| !s.is_alive()) {
        *slot = None;
    }
    if slot.is_none() {
        if !may_start {
            return Err(ScanError::Failed(
                "the admin Scanner is no longer running".into(),
            ));
        }
        if declined.load(Ordering::Relaxed) {
            return Err(ScanError::ElevationDeclined);
        }
        match Scanner::start(exe, Launch::Elevated) {
            Ok(s) => *slot = Some(s),
            Err(e) => {
                if matches!(e, ScanError::ElevationDeclined) {
                    declined.store(true, Ordering::Relaxed);
                }
                return Err(e);
            }
        }
    }
    let Some(scanner) = slot.as_mut() else {
        return Err(ScanError::ScannerStopped);
    };
    let r = ask(scanner);
    if matches!(r, Err(ScanError::ScannerStopped | ScanError::BadResult(_))) {
        *slot = None; // start a fresh one next time
    }
    r
}

/// The one line shown when a Fast Scan was wanted but a Walk Scan ran instead.
fn fallback_note(e: &ScanError) -> String {
    match e {
        ScanError::ElevationDeclined => {
            "Walk Scan used: Fast Scan needs admin rights, and the request was declined.".into()
        }
        e => format!("Walk Scan used: Fast Scan could not run ({e})."),
    }
}

/// `shifttree-scan.exe` sits next to the app's own exe (built by
/// `beforeDevCommand` / `beforeBuildCommand`, or bundled alongside it).
fn scanner_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("shifttree-scan.exe")))
        .ok_or("Can't tell where the app is installed")?;
    if exe.is_file() {
        Ok(exe)
    } else {
        Err(format!(
            "The scanner is missing: {} (build it with `cargo build -p shifttree-scan`)",
            exe.display()
        ))
    }
}

#[tauri::command]
fn cancel_scan(state: State<'_, AppState>) {
    if let Some(c) = lock(&state.cancel).as_ref() {
        c.store(true, Ordering::Relaxed);
    }
}

fn current_tree(state: &AppState) -> Result<Arc<Tree>, String> {
    lock(&state.tree)
        .clone()
        .ok_or_else(|| "Nothing has been scanned yet".to_string())
}

fn size_kind(by: &str) -> SizeKind {
    if by == "logical" {
        SizeKind::Logical
    } else {
        SizeKind::OnDisk
    }
}

/// The treemap of folder `id` for a `width` × `height` view (CSS px), in the
/// binary layout of `treemap::encode` (docs/adr/0005).
#[tauri::command]
fn treemap(
    state: State<'_, AppState>,
    id: u32,
    by: String,
    width: f32,
    height: f32,
    filter: Option<FileFilter>,
    rule: Option<String>,
) -> Result<tauri::ipc::Response, String> {
    let tree = current_tree(&state)?;
    let folder = tree.entry(id).ok_or("That item is no longer in the scan")?;
    let opts = map_options(&state, &tree, &by, (width, height), filter, rule)?;
    let layout = treemap::layout(&tree, folder, &opts);
    Ok(tauri::ipc::Response::new(treemap::encode(&tree, &layout)))
}

/// The treemap of folder `id` as the scan saved at `since` had it, with today's ids
/// (`treemap::encode_past`). That scan is read again each time rather than kept in memory.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn treemap_before(
    state: State<'_, AppState>,
    version: u32,
    since: u64,
    id: u32,
    by: String,
    width: f32,
    height: f32,
    filter: Option<FileFilter>,
) -> Result<tauri::ipc::Response, String> {
    let new = tree_at(&state, version)?;
    let folder = new.entry(id).ok_or("That item is no longer in the scan")?;
    let store = store_of(&state)?;
    let opts = plain_options(&by, (width, height), filter)?;
    tauri::async_runtime::spawn_blocking(move || {
        let info = store
            .list(new.volume())
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|i| i.taken_at == since)
            .ok_or("That saved scan is no longer there")?;
        let old = store
            .load(&info)
            .map_err(|e| format!("That saved scan can't be opened: {e}"))?;
        treemap::encode_past(&old.tree, &new, folder, &opts)
            .map(tauri::ipc::Response::new)
            .ok_or_else(|| "This folder was not there yet at the last scan".to_owned())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The same as [`treemap`], as a sunburst: rings of arcs around the folder in view, in
/// the binary layout of `treemap::encode_rings`.
#[tauri::command]
fn sunburst(
    state: State<'_, AppState>,
    id: u32,
    by: String,
    width: f32,
    height: f32,
    filter: Option<FileFilter>,
    rule: Option<String>,
) -> Result<tauri::ipc::Response, String> {
    let tree = current_tree(&state)?;
    let folder = tree.entry(id).ok_or("That item is no longer in the scan")?;
    let opts = map_options(&state, &tree, &by, (width, height), filter, rule)?;
    let rings = treemap::rings(&tree, folder, &opts);
    Ok(tauri::ipc::Response::new(treemap::encode_rings(
        &tree, &rings,
    )))
}

/// What the page asked a treemap or sunburst to show, and how big.
fn map_options(
    state: &AppState,
    tree: &Arc<Tree>,
    by: &str,
    size: (f32, f32),
    filter: Option<FileFilter>,
    rule: Option<String>,
) -> Result<treemap::Options, String> {
    let only = rule.map(|r| {
        suggestions_for(state, tree)
            .iter()
            .filter(|s| s.rule == r)
            .map(|s| s.entry)
            .collect()
    });
    Ok(treemap::Options {
        only,
        reclaim: Some(reclaim_for(state, tree)),
        ..plain_options(by, size, filter)?
    })
}

/// [`map_options`] without what is only known of the current Tree.
fn plain_options(
    by: &str,
    (width, height): (f32, f32),
    filter: Option<FileFilter>,
) -> Result<treemap::Options, String> {
    Ok(treemap::Options {
        width: width.clamp(0.0, 16_384.0),
        height: height.clamp(0.0, 16_384.0),
        by: size_kind(by),
        filter: filter.map(FileFilter::into_filter).transpose()?,
        ..treemap::Options::default()
    })
}

/// A filter from the page: a group (its number in `treemap::Group`) and optionally one
/// extension in it ("" for files without one), or a band of the Age tab.
#[derive(Deserialize)]
#[serde(untagged)]
enum FileFilter {
    Type { group: u8, ext: Option<String> },
    Age { age: usize },
}

impl FileFilter {
    fn into_filter(self) -> Result<treemap::Filter, String> {
        let (group, ext) = match self {
            Self::Age { age } => {
                return treemap::Filter::age(age, saved::now()).ok_or("Unknown age".into());
            }
            Self::Type { group, ext } => (group, ext),
        };
        let group = *treemap::Group::ALL
            .get(usize::from(group))
            .ok_or("Unknown file type")?;
        Ok(match ext {
            None => treemap::Filter::group(group),
            Some(e) if e.is_empty() => treemap::Filter::ext(group, treemap::Ext::None),
            Some(e) => treemap::Filter::ext(group, treemap::Ext::Named(e.to_ascii_lowercase())),
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExtRow {
    /// The extension without the dot; empty unless `kind` is "named".
    ext: String,
    /// "named", "none" (no extension), "rest" (the smaller extensions summed) or
    /// "folder" (space folders take themselves).
    kind: &'static str,
    size: u64,
    files: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GroupRow {
    group: u8,
    size: u64,
    files: u64,
    exts: Vec<ExtRow>,
}

/// Space by file type under folder `id` (the Types panel).
#[tauri::command]
fn types(state: State<'_, AppState>, id: u32, by: String) -> Result<Vec<GroupRow>, String> {
    let tree = current_tree(&state)?;
    let folder = tree.entry(id).ok_or("That item is no longer in the scan")?;
    let b = treemap::breakdown(&tree, folder, size_kind(&by));
    Ok(b.groups
        .into_iter()
        .map(|g| GroupRow {
            group: g.group as u8,
            size: g.size,
            files: g.files,
            exts: g
                .exts
                .into_iter()
                .map(|e| {
                    let (ext, kind) = match e.ext {
                        treemap::Ext::Named(n) => (n, "named"),
                        treemap::Ext::None => (String::new(), "none"),
                        treemap::Ext::Rest => (String::new(), "rest"),
                        treemap::Ext::FolderData => (String::new(), "folder"),
                    };
                    ExtRow {
                        ext,
                        kind,
                        size: e.size,
                        files: e.files,
                    }
                })
                .collect(),
        })
        .collect())
}

#[derive(Serialize)]
struct AgeRow {
    size: u64,
    files: u64,
}

#[derive(Serialize)]
struct AgeRows {
    /// Newest first; the last is files whose date is not known.
    bands: Vec<AgeRow>,
    folders: u64,
}

/// Space by how long ago files under folder `id` were last changed (the Age tab).
#[tauri::command]
fn ages(state: State<'_, AppState>, id: u32, by: String) -> Result<AgeRows, String> {
    let tree = current_tree(&state)?;
    let folder = tree.entry(id).ok_or("That item is no longer in the scan")?;
    let a = treemap::ages(&tree, folder, size_kind(&by), saved::now());
    Ok(AgeRows {
        bands: a
            .bands
            .iter()
            .map(|b| AgeRow {
                size: b.size,
                files: b.files,
            })
            .collect(),
        folders: a.folders,
    })
}

/// At most this many files in the filtered list.
const FILTERED_LIMIT: usize = 1000;

/// The largest files a filter shows under folder `id`, with their paths.
#[tauri::command]
fn filtered_files(
    state: State<'_, AppState>,
    id: u32,
    by: String,
    filter: FileFilter,
) -> Result<Vec<Described>, String> {
    let tree = current_tree(&state)?;
    let folder = tree.entry(id).ok_or("That item is no longer in the scan")?;
    let filter = filter.into_filter()?;
    Ok(
        treemap::largest(&tree, folder, size_kind(&by), &filter, FILTERED_LIMIT)
            .into_iter()
            .map(|e| Described {
                row: view::row(&tree, e),
                path: tree.path(e),
            })
            .collect(),
    )
}

/// At most this many items listed per Cleanup Rule.
const CLEANUP_LIMIT: usize = 500;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CleanupItem {
    row: view::Row,
    path: String,
    risk: &'static str,
    /// Why the risk is higher than the rule's.
    warnings: Vec<String>,
    /// When anything in it last changed (Unix seconds), if known.
    modified: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CleanupGroup {
    rule: String,
    name: String,
    risk: &'static str,
    why: String,
    command: Option<String>,
    size: u64,
    count: usize,
    more: usize,
    items: Vec<CleanupItem>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Cleanup {
    /// What was wrong with the user's `rules.toml` (then only built-in rules are used).
    rule_error: Option<String>,
    groups: Vec<CleanupGroup>,
    safe: u64,
    caution: u64,
    tools: u64,
    dont_touch: u64,
}

fn risk_name(r: rules::Risk) -> &'static str {
    match r {
        rules::Risk::Safe => "safe",
        rules::Risk::Caution => "caution",
        rules::Risk::DontTouch => "dont-touch",
    }
}

/// What the Cleanup Rules found in the whole Scan (the Cleanup tab).
#[tauri::command]
async fn cleanup(state: State<'_, AppState>) -> Result<Cleanup, String> {
    let tree = current_tree(&state)?;
    let found = suggestions_for(&state, &tree);
    let r = rules_of(&state);
    let rules = &r.rules;
    let now = u32::try_from(saved::now()).unwrap_or(u32::MAX);
    let s = rules::summarize(rules, found.as_ref().clone(), CLEANUP_LIMIT, now);
    Ok(Cleanup {
        rule_error: r.error.clone(),
        safe: s.safe,
        caution: s.caution,
        tools: s.tools,
        dont_touch: s.dont_touch,
        groups: s
            .groups
            .into_iter()
            .map(|g| CleanupGroup {
                rule: g.rule,
                name: g.name,
                risk: risk_name(g.risk),
                why: g.why,
                command: g.command,
                size: g.size,
                count: g.count,
                more: g.more,
                items: g
                    .items
                    .into_iter()
                    .map(|i| CleanupItem {
                        row: view::row(&tree, i.entry),
                        path: tree.path(i.entry),
                        risk: risk_name(i.risk),
                        warnings: i.warnings,
                        modified: i.modified,
                    })
                    .collect(),
            })
            .collect(),
    })
}

/// What is ticked in the Cleanup tab (`rules::Picks`).
#[derive(Deserialize)]
struct PicksArg {
    rules: Vec<String>,
    add: Vec<u32>,
    remove: Vec<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReviewItem {
    row: view::Row,
    path: String,
    risk: &'static str,
    rule: String,
    warnings: Vec<String>,
    /// For a duplicate: a copy that stays.
    stays: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DriveFree {
    root: String,
    free: u64,
}

/// The Review screen: exactly what a delete of these ticks would move.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Review {
    count: usize,
    safe: u64,
    caution: u64,
    /// The largest `limit` items.
    items: Vec<ReviewItem>,
    drives: Vec<DriveFree>,
}

/// What the ticks in the Cleanup tab add up to; with `limit` > 0, also the items
/// themselves (biggest first) and the drives they are on.
#[tauri::command]
async fn review(
    state: State<'_, AppState>,
    version: u32,
    picks: PicksArg,
    limit: usize,
) -> Result<Review, String> {
    let tree = tree_at(&state, version)?;
    let found = suggestions_for(&state, &tree);
    let picks = rules::Picks {
        rules: picks.rules,
        add: picks
            .add
            .into_iter()
            .filter_map(|i| tree.entry(i))
            .collect(),
        remove: picks
            .remove
            .into_iter()
            .filter_map(|i| tree.entry(i))
            .collect(),
    };
    let chosen = rules::picked(&found, &picks);
    let (mut safe, mut caution) = (0, 0);
    for s in &chosen {
        match s.risk {
            rules::Risk::Safe => safe += s.size,
            _ => caution += s.size,
        }
    }
    let mut drives: Vec<DriveFree> = Vec::new();
    {
        for s in &chosen {
            let Some((root, free)) = recycle::drive_free(&tree.os_path(s.entry)) else {
                continue;
            };
            if !drives.iter().any(|d| d.root.eq_ignore_ascii_case(&root)) {
                drives.push(DriveFree { root, free });
            }
            // A Scan is of one drive, so the first item settles it (a few, when listing).
            if limit == 0 || (drives.len() == 1 && chosen.len() > 8) {
                break;
            }
        }
    }
    Ok(Review {
        count: chosen.len(),
        safe,
        caution,
        items: chosen
            .iter()
            .take(limit)
            .map(|s| ReviewItem {
                row: view::row(&tree, s.entry),
                path: tree.path(s.entry),
                risk: risk_name(s.risk),
                rule: s.rule.clone(),
                warnings: s.warnings.clone(),
                stays: None,
            })
            .collect(),
        drives,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeletedItem {
    path: String,
    name: String,
    /// "moved", "skipped" or "failed".
    outcome: &'static str,
    reason: String,
    size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DriveAfter {
    root: String,
    free_before: u64,
    free_after: u64,
    bin_bytes: u64,
    bin_items: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Deleted {
    /// The Tree without them (`AppState::version`), which `keep` is about.
    version: u32,
    items: Vec<DeletedItem>,
    moved: u64,
    moved_count: usize,
    drives: Vec<DriveAfter>,
    cancelled: bool,
    /// The new ids of `keep`, or null for those deleted.
    keep: Vec<Option<u32>>,
}

#[derive(Clone, Serialize)]
struct DeleteProgress {
    done: usize,
    total: usize,
}

/// Moves exactly the items these ticks pick to the Recycle Bin (docs/adr/0009), then
/// updates the Scan without them. `keep` are ids the page holds on to (the folder in
/// view, the selection): their new ids come back.
#[tauri::command]
async fn delete_picked(
    app: AppHandle,
    state: State<'_, AppState>,
    version: u32,
    picks: PicksArg,
    keep: Vec<u32>,
) -> Result<Deleted, String> {
    let _busy = live::Busy::new(&state);
    let tree = tree_at(&state, version)?;
    let found = suggestions_for(&state, &tree);
    let picks = rules::Picks {
        rules: picks.rules,
        add: picks
            .add
            .into_iter()
            .filter_map(|i| tree.entry(i))
            .collect(),
        remove: picks
            .remove
            .into_iter()
            .filter_map(|i| tree.entry(i))
            .collect(),
    };
    let ids: Vec<EntryId> = rules::picked(&found, &picks)
        .iter()
        .map(|s| s.entry)
        .collect();
    move_to_bin(app, &state, tree, ids, None, keep).await
}

/// Moves `ids` to the Recycle Bin and updates the Scan, and the duplicates found in it,
/// without them. With `kept` (for each id, the copies that stay), each must first match
/// one of those byte for byte.
async fn move_to_bin(
    app: AppHandle,
    state: &AppState,
    tree: Arc<Tree>,
    ids: Vec<EntryId>,
    kept: Option<HashMap<EntryId, Vec<PathBuf>>>,
    keep: Vec<u32>,
) -> Result<Deleted, String> {
    let cancel = Arc::new(AtomicBool::new(false));
    *lock(&state.delete_cancel) = Some(cancel.clone());
    let protected = rules_of(state).protected.clone();
    let t = tree.clone();
    let report = tauri::async_runtime::spawn_blocking(move || {
        let mut last = std::time::Instant::now();
        recycle::move_if(
            &t,
            &ids,
            &protected,
            &recycle::WindowsBins,
            &mut |id| match &kept {
                None => Ok(None),
                Some(kept) => {
                    let stay = kept.get(&id).map_or(&[][..], Vec::as_slice);
                    dupes::verify_copy(&t.os_path(id), stay, &cancel).map(Some)
                }
            },
            &cancel,
            &mut |done, total| {
                if done == total || last.elapsed().as_millis() >= 100 {
                    last = std::time::Instant::now();
                    let _ = app.emit("delete-progress", DeleteProgress { done, total });
                }
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?;
    *lock(&state.delete_cancel) = None;

    let moved: Vec<EntryId> = report
        .results
        .iter()
        .filter(|(_, o)| matches!(o, recycle::Outcome::Moved { .. }))
        .map(|(id, _)| *id)
        .collect();
    let (after, remap) = tree.without(&moved);
    let keep = keep
        .into_iter()
        .map(|i| tree.entry(i).and_then(|e| remap.get(e)).map(EntryId::index))
        .collect();
    {
        let mut current = lock(&state.tree);
        // Only if no new Scan replaced it meanwhile.
        if current.as_ref().is_some_and(|c| Arc::ptr_eq(c, &tree)) {
            let after = Arc::new(after);
            let mut found = lock(&state.dupes);
            if let Some((k, groups)) = found.as_mut()
                && std::ptr::eq(k.as_ptr(), Arc::as_ptr(&tree))
            {
                *groups = dupes::remap(groups, &remap);
                *k = Arc::downgrade(&after);
            }
            *current = Some(after);
            state.version.fetch_add(1, Ordering::SeqCst);
        }
    }
    Ok(Deleted {
        version: state.version.load(Ordering::SeqCst),
        items: report
            .results
            .iter()
            .map(|(id, o)| {
                let (outcome, reason, size) = match o {
                    recycle::Outcome::Moved { size } => ("moved", String::new(), *size),
                    recycle::Outcome::Skipped(why) => {
                        ("skipped", why.clone(), tree.size(*id, SizeKind::OnDisk))
                    }
                    recycle::Outcome::Failed(why) => {
                        ("failed", why.clone(), tree.size(*id, SizeKind::OnDisk))
                    }
                };
                DeletedItem {
                    path: tree.path(*id),
                    name: tree.name(*id).to_owned(),
                    outcome,
                    reason,
                    size,
                }
            })
            .collect(),
        moved: report.moved,
        moved_count: moved.len(),
        drives: report
            .drives
            .into_iter()
            .map(|d| DriveAfter {
                root: d.root,
                free_before: d.free_before,
                free_after: d.free_after,
                bin_bytes: d.bin_bytes,
                bin_items: d.bin_items,
            })
            .collect(),
        cancelled: report.cancelled,
        keep,
    })
}

#[tauri::command]
fn cancel_delete(state: State<'_, AppState>) {
    if let Some(c) = lock(&state.delete_cancel).as_ref() {
        c.store(true, Ordering::Relaxed);
    }
}

/// At most this many duplicate groups are sent to the page.
const DUPES_SHOWN: usize = 500;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DupFile {
    row: view::Row,
    path: String,
    risk: &'static str,
    /// Why it isn't simply safe to delete.
    why: Option<String>,
    /// When it last changed (Unix seconds), if known.
    modified: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DupGroupView {
    /// Its place in the full list, for `confirm_duplicates`.
    index: usize,
    size: u64,
    wasted: u64,
    exact: bool,
    files: Vec<DupFile>,
}

/// The duplicates found in the Scan, biggest savings first.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Duplicates {
    groups: Vec<DupGroupView>,
    /// All groups, listed or not.
    count: usize,
    wasted: u64,
    /// Some groups are only probable (fingerprint, not every byte, compared).
    probable: bool,
    cancelled: bool,
}

fn duplicates_view(
    state: &AppState,
    tree: &Tree,
    groups: &[dupes::DupGroup],
    cancelled: bool,
) -> Duplicates {
    let rules = rules_of(state);
    let mut judge = dupes::Judge::new(tree, &rules.protected);
    Duplicates {
        count: groups.len(),
        wasted: groups.iter().map(dupes::DupGroup::wasted).sum(),
        probable: groups.iter().any(|g| !g.exact),
        cancelled,
        groups: groups
            .iter()
            .enumerate()
            .take(DUPES_SHOWN)
            .map(|(index, g)| DupGroupView {
                index,
                size: g.size,
                wasted: g.wasted(),
                exact: g.exact,
                files: g
                    .files
                    .iter()
                    .map(|&e| {
                        let (risk, why) = judge.risk(e);
                        DupFile {
                            row: view::row(tree, e),
                            path: tree.path(e),
                            risk: risk_name(risk),
                            why,
                            modified: tree.modified(e),
                        }
                    })
                    .collect(),
            })
            .collect(),
    }
}

#[derive(Clone, Serialize)]
struct DupesProgress {
    done: usize,
    total: usize,
}

/// Finds duplicate files of at least `min_size` bytes in the Scan (reads only a few
/// parts of each; see the dupes crate).
#[tauri::command]
async fn find_duplicates(
    app: AppHandle,
    state: State<'_, AppState>,
    min_size: u64,
) -> Result<Duplicates, String> {
    let _busy = live::Busy::new(&state);
    let tree = current_tree(&state)?;
    let cancel = Arc::new(AtomicBool::new(false));
    if let Some(previous) = lock(&state.dupes_cancel).replace(cancel.clone()) {
        previous.store(true, Ordering::Relaxed);
    }
    let t = tree.clone();
    let c = cancel.clone();
    let groups = tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let known = state.fingerprints.get_or_init(saved::load_fingerprints);
        let mut last = Instant::now();
        let groups = dupes::find(
            &t,
            &dupes::Options {
                min_size: min_size.max(1),
                cancel: &c,
                known,
            },
            &mut |done, total| {
                if done == total || last.elapsed().as_millis() >= 100 {
                    last = Instant::now();
                    let _ = app.emit("dupes-progress", DupesProgress { done, total });
                }
            },
        );
        saved::save_fingerprints(known);
        groups
    })
    .await
    .map_err(|e| e.to_string())?;
    let cancelled = cancel.load(Ordering::Relaxed);
    let view = duplicates_view(&state, &tree, &groups, cancelled);
    *lock(&state.dupes) = Some((Arc::downgrade(&tree), groups));
    Ok(view)
}

/// The duplicates last found in this Scan, if any (the tab shows them again).
#[tauri::command]
async fn duplicates(state: State<'_, AppState>) -> Result<Option<Duplicates>, String> {
    let tree = current_tree(&state)?;
    Ok(found_in(&state, &tree)
        .ok()
        .map(|groups| duplicates_view(&state, &tree, &groups, false)))
}

/// The duplicates last found in `tree`.
fn found_in(state: &AppState, tree: &Arc<Tree>) -> Result<Vec<dupes::DupGroup>, String> {
    lock(&state.dupes)
        .as_ref()
        .filter(|(k, _)| std::ptr::eq(k.as_ptr(), Arc::as_ptr(tree)))
        .map(|(_, groups)| groups.clone())
        .ok_or_else(|| "The scan changed since; find duplicates again".into())
}

/// The copies in the listed groups that a keep rule would delete, for ticking.
#[tauri::command]
async fn extra_copies(
    state: State<'_, AppState>,
    version: u32,
    keep: String,
) -> Result<Vec<u32>, String> {
    let keep = match keep.as_str() {
        "outside-downloads" => dupes::Keep::OutsideDownloads,
        "oldest" => dupes::Keep::Oldest,
        "newest" => dupes::Keep::Newest,
        "shortest-path" => dupes::Keep::ShortestPath,
        _ => return Err(format!("unknown keep rule {keep}")),
    };
    let tree = tree_at(&state, version)?;
    let groups = found_in(&state, &tree)?;
    let rules = rules_of(&state);
    let mut judge = dupes::Judge::new(&tree, &rules.protected);
    Ok(groups
        .iter()
        .take(DUPES_SHOWN)
        .flat_map(|g| dupes::extra_copies(&mut judge, g, keep))
        .map(EntryId::index)
        .collect())
}

/// The Review screen for ticked copies, like [`review`] for the Cleanup tab.
#[tauri::command]
async fn review_copies(
    state: State<'_, AppState>,
    version: u32,
    ids: Vec<u32>,
    limit: usize,
) -> Result<Review, String> {
    let tree = tree_at(&state, version)?;
    let mut plan = copies_plan(&state, &tree, &ids)?;
    plan.sort_by_key(|(e, _)| std::cmp::Reverse(tree.size(*e, SizeKind::OnDisk)));
    let rules = rules_of(&state);
    let mut judge = dupes::Judge::new(&tree, &rules.protected);
    let (mut safe, mut caution) = (0, 0);
    let mut items = Vec::new();
    // Those that need care are always listed, before the others.
    let mut rest = Vec::new();
    for (e, stay) in &plan {
        let (risk, why) = judge.risk(*e);
        let size = tree.size(*e, SizeKind::OnDisk);
        let item = ReviewItem {
            row: view::row(&tree, *e),
            path: tree.path(*e),
            risk: risk_name(risk),
            rule: String::new(),
            warnings: why.into_iter().collect(),
            stays: stay.first().map(|&s| tree.path(s)),
        };
        if risk == rules::Risk::Safe {
            safe += size;
            rest.push(item);
        } else {
            caution += size;
            items.push(item);
        }
    }
    rest.truncate(limit.saturating_sub(items.len()));
    items.append(&mut rest);
    Ok(Review {
        count: plan.len(),
        safe,
        caution,
        items,
        // A Scan is of one drive.
        drives: plan
            .first()
            .and_then(|(e, _)| recycle::drive_free(&tree.os_path(*e)))
            .map(|(root, free)| DriveFree { root, free })
            .into_iter()
            .collect(),
    })
}

/// Moves ticked copies to the Recycle Bin, like [`delete_picked`]. Each is compared
/// byte for byte with a copy that stays just before it goes.
#[tauri::command]
async fn delete_copies(
    app: AppHandle,
    state: State<'_, AppState>,
    version: u32,
    ids: Vec<u32>,
    keep: Vec<u32>,
) -> Result<Deleted, String> {
    let _busy = live::Busy::new(&state);
    let tree = tree_at(&state, version)?;
    let plan = copies_plan(&state, &tree, &ids)?;
    let ids = plan.iter().map(|(e, _)| *e).collect();
    let kept = plan
        .into_iter()
        .map(|(e, stay)| (e, stay.into_iter().map(|s| tree.os_path(s)).collect()))
        .collect();
    move_to_bin(app, &state, tree, ids, Some(kept), keep).await
}

/// Each ticked copy with the copies that stay ([`dupes::plan`]).
fn copies_plan(
    state: &AppState,
    tree: &Arc<Tree>,
    ids: &[u32],
) -> Result<Vec<(EntryId, Vec<EntryId>)>, String> {
    let ids: Vec<EntryId> = ids.iter().filter_map(|&i| tree.entry(i)).collect();
    dupes::plan(&found_in(state, tree)?, &ids)
}

#[tauri::command]
fn cancel_duplicates(state: State<'_, AppState>) {
    if let Some(c) = lock(&state.dupes_cancel).as_ref() {
        c.store(true, Ordering::Relaxed);
    }
}

/// Compares every byte of one group (by its `index`): it becomes exact, splits, or
/// goes. Returns the whole list again.
#[tauri::command]
async fn confirm_duplicates(
    state: State<'_, AppState>,
    version: u32,
    index: usize,
) -> Result<Duplicates, String> {
    let _busy = live::Busy::new(&state);
    let tree = tree_at(&state, version)?;
    let group = found_in(&state, &tree)?
        .get(index)
        .cloned()
        .ok_or("That group is no longer there")?;
    let t = tree.clone();
    let sure = tauri::async_runtime::spawn_blocking(move || dupes::confirm(&t, &group))
        .await
        .map_err(|e| e.to_string())?;
    let mut slot = lock(&state.dupes);
    let Some((_, groups)) = slot
        .as_mut()
        .filter(|(k, _)| std::ptr::eq(k.as_ptr(), Arc::as_ptr(&tree)))
    else {
        return Err("The scan changed since; find duplicates again".into());
    };
    if index < groups.len() {
        groups.splice(index..=index, sure);
        dupes::sort_groups(groups);
    }
    let groups = groups.clone();
    drop(slot);
    Ok(duplicates_view(&state, &tree, &groups, false))
}

/// Looks for changes since the results on screen were made (Live Update).
#[tauri::command]
async fn look_for_changes(
    app: AppHandle,
    window: tauri::WebviewWindow,
) -> Result<live::Looked, String> {
    if window.is_minimized().unwrap_or(false) {
        return Ok(live::Looked::Later);
    }
    tauri::async_runtime::spawn_blocking(move || live::look(&app.state::<AppState>(), scanner_exe))
        .await
        .map_err(|e| e.to_string())
}

/// Puts what `look_for_changes` found on screen; null if that can't be done now.
/// `version` is that of the results on screen, `folder` the one in view, and `keep` other
/// ids the page holds on to.
#[tauri::command]
async fn show_changes(
    state: State<'_, AppState>,
    version: u32,
    folder: u32,
    keep: Vec<u32>,
) -> Result<Option<live::Shown>, String> {
    Ok(live::show(&state, version, folder, &keep))
}

/// Drops what `look_for_changes` found.
#[tauri::command]
async fn forget_changes(state: State<'_, AppState>) -> Result<(), String> {
    *lock(&state.next) = None;
    Ok(())
}

/// One item for a tooltip: its row and full path.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Described {
    row: view::Row,
    path: String,
}

#[tauri::command]
fn describe(state: State<'_, AppState>, id: u32) -> Result<Described, String> {
    let tree = current_tree(&state)?;
    let entry = tree.entry(id).ok_or("That item is no longer in the scan")?;
    Ok(Described {
        row: view::row(&tree, entry),
        path: tree.path(entry),
    })
}

/// The ids from the root down to `id`, both included.
#[tauri::command]
fn ancestors(state: State<'_, AppState>, id: u32) -> Result<Vec<u32>, String> {
    let tree = current_tree(&state)?;
    let mut cur = tree.entry(id);
    let mut out = Vec::new();
    while let Some(c) = cur {
        out.push(c.index());
        cur = tree.parent(c);
    }
    out.reverse();
    Ok(out)
}

#[tauri::command]
fn children(
    state: State<'_, AppState>,
    id: u32,
    by: String,
    limit: usize,
) -> Result<view::Listing, String> {
    let tree = current_tree(&state)?;
    let folder = tree.entry(id).ok_or("That item is no longer in the scan")?;
    let by = if by == "logical" {
        SizeKind::Logical
    } else {
        SizeKind::OnDisk
    };
    Ok(view::list(&tree, folder, by, limit.clamp(1, 5000)))
}

/// The folder holding the item at `path`, to show it in the list.
#[tauri::command]
fn locate(state: State<'_, AppState>, path: String) -> Result<Option<u32>, String> {
    let tree = current_tree(&state)?;
    Ok(view::find(&tree, &path).map(|id| tree.parent(id).unwrap_or(id).index()))
}

#[tauri::command]
fn reveal(app: AppHandle, state: State<'_, AppState>, id: u32) -> Result<(), String> {
    let tree = current_tree(&state)?;
    let entry = tree.entry(id).ok_or("That item is no longer in the scan")?;
    app.opener()
        .reveal_item_in_dir(tree.os_path(entry))
        .map_err(|e| e.to_string())
}

/// Items smaller than this are left out of exports: a whole drive would otherwise make a
/// file of hundreds of MB. `shifttree-cli` can export everything.
const EXPORT_MIN: u64 = 1 << 20;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Exported {
    items: u64,
    left_out: u64,
}

/// Writes folder `id` of the Scan to `path`: JSON if it ends in `.json`, else CSV.
#[tauri::command]
async fn export_folder(
    state: State<'_, AppState>,
    id: u32,
    path: PathBuf,
    scanned_at: Option<u64>,
) -> Result<Exported, String> {
    let tree = current_tree(&state)?;
    let from = tree.entry(id).ok_or("That folder is no longer there")?;
    let json = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let opts = export::Options {
        format: if json {
            export::Format::Json
        } else {
            export::Format::Csv
        },
        min_size: EXPORT_MIN,
        folders_only: false,
        scanned_at,
    };
    let done = tauri::async_runtime::spawn_blocking(move || {
        export::write_file(&tree, from, &opts, &path)
            .map_err(|e| format!("Could not write {}: {e}", path.display()))
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(Exported {
        items: done.items,
        left_out: done.left_out,
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            drives,
            scan,
            cancel_scan,
            look_for_changes,
            show_changes,
            forget_changes,
            locate,
            treemap,
            treemap_before,
            sunburst,
            describe,
            ancestors,
            types,
            filtered_files,
            ages,
            cleanup,
            review,
            delete_picked,
            recent_scans,
            open_saved,
            data_folder,
            set_data_folder,
            cancel_delete,
            find_duplicates,
            duplicates,
            cancel_duplicates,
            confirm_duplicates,
            extra_copies,
            review_copies,
            delete_copies,
            children,
            reveal,
            export_folder
        ])
        .run(tauri::generate_context!());
    if let Err(e) = app {
        eprintln!("ShiftTree could not start: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_instant_rescan_keeps_what_is_known_of_unreadable_folders()
    -> Result<(), Box<dyn std::error::Error>> {
        let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
        std::fs::create_dir_all(&target)?;
        let dir = tempfile::tempdir_in(target.canonicalize()?)?;
        // Without `\\?\\`, as folders are picked in the app.
        let root = PathBuf::from(dir.path().to_string_lossy().trim_start_matches(r"\\?\"));
        let locked = root.join("locked");
        std::fs::create_dir_all(&locked)?;
        std::fs::create_dir_all(root.join("open"))?;
        let icacls = |args: &[&str]| {
            std::process::Command::new("icacls")
                .arg(&locked)
                .args(args)
                .output()
        };
        icacls(&["/deny", "*S-1-1-0:(RD)"])?;
        let since = Position::now(&root);
        let scan = scan_walk::walk(&root, &Default::default());
        std::fs::write(root.join(r"open\new.bin"), [1u8; 5000])?;
        let rescan = scan.map(|scan| {
            since.map(|since| {
                let walked = Walked {
                    path: root.display().to_string(),
                    since,
                    skipped: vec![SkippedItem {
                        path: locked.clone(),
                        reason: "access denied".into(),
                    }],
                    fast: false,
                };
                instant_rescan(&scan.tree, &root, &walked, &Arc::default(), None)
            })
        });
        icacls(&["/remove:d", "*S-1-1-0"])?;
        let Some(rescan) = rescan? else {
            eprintln!("skipped: this drive has no change journal");
            return Ok(());
        };
        let (outcome, _, folders) = rescan?;
        assert!(folders >= 1);
        assert_eq!(outcome.skipped_total, 1);
        assert_eq!(outcome.skipped.len(), 1);
        assert_eq!(outcome.skipped[0].path, locked);
        let t = &outcome.tree;
        assert_eq!(t.size(t.root(), SizeKind::Logical), 5000);
        Ok(())
    }
}
