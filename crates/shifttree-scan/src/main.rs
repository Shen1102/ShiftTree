//! The Scanner: runs Scans for the app and sends back each Tree.
//!
//! Started by the app as `shifttree-scan --pipe <name>`; it obeys only Scan and
//! Cancel, serves one Scan after another, and exits when the app goes away.

fn main() {
    #[cfg(windows)]
    std::process::exit(scanner::run());
    #[cfg(not(windows))]
    {
        eprintln!("shifttree-scan currently runs on Windows only");
        std::process::exit(2);
    }
}

#[cfg(windows)]
mod scanner {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use scan_ntfs::{FastError, FastOptions, fast_scan};
    use scan_walk::{LivePreview, WalkError, WalkOptions, walk};
    use shifttree_core::{Snapshot, Tree};
    use shifttree_scan::pipe::{self, PipeEnd};
    use shifttree_scan::protocol::{self, Event, Mode, Request, SkippedItem};

    /// Most skipped folders sent by name; the total is always sent.
    const MAX_SKIPPED_SENT: usize = 1000;

    struct Job {
        path: PathBuf,
        mode: Mode,
        threads: u32,
        preview_ms: u32,
    }

    /// Most folder rows in a preview; the rest go in "Other".
    const PREVIEW_FOLDERS: usize = 128;

    /// What the scan threads update and the reporting loop reads.
    #[derive(Default)]
    struct Live {
        progress: Arc<AtomicU64>,
        total: Arc<AtomicU64>,
        preview: Arc<LivePreview>,
    }

    pub fn run() -> i32 {
        let args: Vec<String> = std::env::args().collect();
        let Some(name) = args
            .iter()
            .position(|a| a == "--pipe")
            .and_then(|i| args.get(i + 1))
        else {
            eprintln!(
                "shifttree-scan {}: started by the ShiftTree app, not by hand",
                env!("CARGO_PKG_VERSION")
            );
            return 2;
        };
        let Ok((mut events, commands)) = pipe::connect(name) else {
            return 3;
        };
        if protocol::write_event(
            &mut events,
            &Event::Hello {
                version: protocol::VERSION,
            },
        )
        .is_err()
        {
            return 3;
        }
        // Commands arrive on their own thread: Scan requests are queued for the main
        // loop, Cancel stops the Scan in progress, and a closed pipe (the app has gone)
        // stops everything.
        let cancel = Arc::new(AtomicBool::new(false));
        let (jobs, next_job) = mpsc::channel::<Job>();
        std::thread::spawn({
            let cancel = cancel.clone();
            move || read_commands(commands, &cancel, &jobs)
        });
        while let Ok(job) = next_job.recv() {
            cancel.store(false, Ordering::Relaxed);
            let event = scan(job, &cancel, &mut events);
            if protocol::write_event(&mut events, &event).is_err() {
                break;
            }
        }
        0
    }

    fn read_commands(mut commands: PipeEnd, cancel: &AtomicBool, jobs: &mpsc::Sender<Job>) {
        loop {
            match protocol::read_request(&mut commands) {
                Ok(Request::Scan {
                    path,
                    mode,
                    threads,
                    preview_ms,
                }) => {
                    if jobs
                        .send(Job {
                            path,
                            mode,
                            threads,
                            preview_ms,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(Request::Cancel) => cancel.store(true, Ordering::Relaxed),
                Err(_) => {
                    cancel.store(true, Ordering::Relaxed);
                    return; // dropping `jobs` ends the main loop
                }
            }
        }
    }

    enum Scanned {
        Done {
            tree: Box<Tree>,
            skipped: Vec<SkippedItem>,
            skipped_total: u64,
            damaged_records: u64,
        },
        Cancelled,
        Failed(String),
    }

    fn scan(job: Job, cancel: &Arc<AtomicBool>, events: &mut PipeEnd) -> Event {
        let live = Live::default();
        let started = Instant::now();
        let previews = job.mode == Mode::Walk && job.preview_ms > 0;
        let preview_every = Duration::from_millis(u64::from(job.preview_ms));
        let tick = Duration::from_millis(100).min(if previews {
            preview_every
        } else {
            Duration::MAX
        });
        let result = std::thread::scope(|s| {
            let work = s.spawn(|| run_job(&job, cancel, &live));
            let mut last_preview = Instant::now();
            let mut send = |e: &Event| {
                if protocol::write_event(events, e).is_err() {
                    cancel.store(true, Ordering::Relaxed);
                }
            };
            while !work.is_finished() {
                std::thread::sleep(tick);
                send(&Event::Progress {
                    entries: live.progress.load(Ordering::Relaxed),
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    total: live.total.load(Ordering::Relaxed),
                });
                if previews && last_preview.elapsed() >= preview_every {
                    last_preview = Instant::now();
                    send(&Event::Preview {
                        rows: live.preview.rows(PREVIEW_FOLDERS),
                    });
                }
            }
            // The final totals, so the preview ends matching the result.
            if previews && !cancel.load(Ordering::Relaxed) {
                send(&Event::Preview {
                    rows: live.preview.rows(PREVIEW_FOLDERS),
                });
            }
            work.join()
        });
        match result {
            Ok(Scanned::Done {
                mut tree,
                skipped,
                skipped_total,
                damaged_records,
            }) => {
                add_unknown(&job.path, &mut tree);
                let taken_at = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                let mut snapshot = Vec::new();
                match (Snapshot {
                    taken_at,
                    tree: *tree,
                })
                .write_to(&mut snapshot)
                {
                    Ok(()) => Event::Done {
                        skipped,
                        skipped_total,
                        damaged_records,
                        snapshot,
                    },
                    Err(e) => Event::Failed {
                        cancelled: false,
                        message: format!("Could not package the result: {e}"),
                    },
                }
            }
            Ok(Scanned::Cancelled) => Event::Failed {
                cancelled: true,
                message: "Scan cancelled".into(),
            },
            Ok(Scanned::Failed(message)) => Event::Failed {
                cancelled: false,
                message,
            },
            Err(_) => Event::Failed {
                cancelled: false,
                message: "The scanner hit an internal error".into(),
            },
        }
    }

    /// Why a folder could not be read, in a few plain words.
    fn reason_text(e: &std::io::Error) -> String {
        match (e.kind(), e.raw_os_error()) {
            (std::io::ErrorKind::PermissionDenied, _) | (_, Some(5)) => "access denied".into(),
            (_, Some(32 | 33)) => "in use by another program".into(),
            (std::io::ErrorKind::NotFound, _) => "removed during the scan".into(),
            _ => e.to_string(),
        }
    }

    /// `D:` or `D:\`: a whole Volume, not a folder in one.
    fn is_volume_root(path: &std::path::Path) -> bool {
        use std::path::Component;
        let mut parts = path.components();
        matches!(parts.next(), Some(Component::Prefix(_)))
            && matches!(parts.next(), None | Some(Component::RootDir))
            && parts.next().is_none()
    }

    /// For a whole Volume, account for used space the Scan could not attribute.
    fn add_unknown(path: &std::path::Path, tree: &mut Tree) {
        if is_volume_root(path)
            && let Some((total, free)) = scan_walk::sys::volume_space(path)
        {
            tree.add_unknown(total.saturating_sub(free));
        }
    }

    fn run_job(job: &Job, cancel: &Arc<AtomicBool>, live: &Live) -> Scanned {
        match job.mode {
            Mode::Walk => {
                let opts = WalkOptions {
                    threads: job.threads as usize,
                    cancel: cancel.clone(),
                    progress: live.progress.clone(),
                    preview: (job.preview_ms > 0).then(|| live.preview.clone()),
                };
                match walk(&job.path, &opts) {
                    Ok(r) => {
                        let skipped_total = r.skipped.len() as u64;
                        let skipped = r
                            .skipped
                            .into_iter()
                            .take(MAX_SKIPPED_SENT)
                            .map(|s| SkippedItem {
                                path: s.path,
                                reason: reason_text(&s.reason),
                            })
                            .collect();
                        Scanned::Done {
                            tree: Box::new(r.tree),
                            skipped,
                            skipped_total,
                            damaged_records: 0,
                        }
                    }
                    Err(WalkError::Cancelled) => Scanned::Cancelled,
                    Err(e) => Scanned::Failed(e.to_string()),
                }
            }
            Mode::Fast => {
                let opts = FastOptions {
                    threads: job.threads as usize,
                    cancel: cancel.clone(),
                    progress: live.progress.clone(),
                    total: live.total.clone(),
                };
                match fast_scan(&job.path, &opts) {
                    Ok(r) => Scanned::Done {
                        tree: Box::new(r.tree),
                        skipped: Vec::new(),
                        skipped_total: 0,
                        damaged_records: r.damaged,
                    },
                    Err(FastError::Cancelled) => Scanned::Cancelled,
                    Err(e) => Scanned::Failed(format!("Fast Scan: {e}")),
                }
            }
        }
    }
}
