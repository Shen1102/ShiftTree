use shifttree_core::{LocalSnapshotStore, RawEntry, Retention, Snapshot, TreeBuilder};

fn snap(volume: &str, taken_at: u64) -> Result<Snapshot, Box<dyn std::error::Error>> {
    let mut b = TreeBuilder::new(volume, 5);
    b.push(RawEntry {
        key: 10,
        parent: 5,
        name: format!("file-{taken_at}"),
        on_disk: 4096 * taken_at,
        ..RawEntry::default()
    });
    Ok(Snapshot {
        taken_at,
        tree: b.finish()?,
    })
}

const ROOMY: Retention = Retention {
    per_volume: 10,
    total_bytes: 2 << 30,
};

#[test]
fn saved_snapshots_are_listed_newest_first_and_load_back() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = tempfile::tempdir()?;
    let store = LocalSnapshotStore::open(dir.path(), ROOMY)?;
    store.save(&snap("C:", 100)?)?;
    store.save(&snap("C:", 300)?)?;
    store.save(&snap(r"\\nas\media", 200)?)?;

    let c = store.list("C:")?;
    assert_eq!(c.iter().map(|i| i.taken_at).collect::<Vec<_>>(), [300, 100]);
    assert_eq!(store.list(r"\\nas\media")?.len(), 1);
    assert_eq!(store.load(&c[1])?, snap("C:", 100)?);
    Ok(())
}

fn times(store: &LocalSnapshotStore, volume: &str) -> Result<Vec<u64>, Box<dyn std::error::Error>> {
    Ok(store.list(volume)?.iter().map(|i| i.taken_at).collect())
}

#[test]
fn only_the_newest_snapshots_per_volume_are_kept() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let store = LocalSnapshotStore::open(
        dir.path(),
        Retention {
            per_volume: 3,
            total_bytes: 2 << 30,
        },
    )?;
    store.save(&snap("D:", 1)?)?;
    for t in 1..=5 {
        store.save(&snap("C:", t)?)?;
    }
    assert_eq!(times(&store, "C:")?, [5, 4, 3]);
    assert_eq!(
        times(&store, "D:")?,
        [1],
        "other Volumes are counted separately"
    );
    Ok(())
}

#[test]
fn the_total_size_cap_deletes_the_oldest_across_volumes_but_never_the_one_just_saved()
-> Result<(), Box<dyn std::error::Error>> {
    let probe = tempfile::tempdir()?;
    let one = LocalSnapshotStore::open(probe.path(), ROOMY)?
        .save(&snap("C:", 1)?)?
        .bytes;

    let dir = tempfile::tempdir()?;
    // Room for about two and a half Snapshots.
    let store = LocalSnapshotStore::open(
        dir.path(),
        Retention {
            per_volume: 10,
            total_bytes: one * 5 / 2,
        },
    )?;
    store.save(&snap("C:", 1)?)?;
    store.save(&snap("D:", 2)?)?;
    store.save(&snap("C:", 3)?)?;
    assert_eq!(times(&store, "C:")?, [3]);
    assert_eq!(times(&store, "D:")?, [2]);

    let tiny = LocalSnapshotStore::open(
        dir.path(),
        Retention {
            per_volume: 10,
            total_bytes: 1,
        },
    )?;
    tiny.save(&snap("C:", 4)?)?;
    assert_eq!(
        times(&tiny, "C:")?,
        [4],
        "the newest Snapshot survives even over the cap"
    );
    assert!(times(&tiny, "D:")?.is_empty());
    Ok(())
}

#[test]
fn pinned_snapshots_are_never_deleted_and_stay_pinned_after_reopening()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let keep_two = Retention {
        per_volume: 2,
        total_bytes: 1,
    };
    {
        let store = LocalSnapshotStore::open(dir.path(), ROOMY)?;
        let first = store.save(&snap("C:", 1)?)?;
        let pinned = store.set_pinned(&first, true)?;
        assert!(pinned.pinned);
        assert_eq!(store.load(&pinned)?, snap("C:", 1)?);
    }
    let store = LocalSnapshotStore::open(dir.path(), keep_two)?;
    for t in 2..=5 {
        store.save(&snap("C:", t)?)?;
    }
    let list = store.list("C:")?;
    assert_eq!(
        list.iter()
            .map(|i| (i.taken_at, i.pinned))
            .collect::<Vec<_>>(),
        [(5, false), (1, true)]
    );

    store.set_pinned(&list[1], false)?;
    store.save(&snap("C:", 6)?)?;
    assert_eq!(
        times(&store, "C:")?,
        [6],
        "unpinned, it is subject to Retention again"
    );
    Ok(())
}

#[test]
fn a_snapshot_is_not_saved_when_it_would_leave_the_drive_nearly_full()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let free = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(10 << 30));
    let f = free.clone();
    let store = LocalSnapshotStore::open(dir.path(), ROOMY)?.keeping_free(5 << 30, move |_| {
        Some(f.load(std::sync::atomic::Ordering::Relaxed))
    });
    store.save(&snap("C:", 100)?)?;
    free.store(5 << 30, std::sync::atomic::Ordering::Relaxed);
    match store.save(&snap("C:", 200)?) {
        Err(shifttree_core::SnapshotError::NoRoom { free }) => assert_eq!(free, 5 << 30),
        other => unreachable!("{other:?}"),
    }
    assert_eq!(times(&store, "C:")?, [100], "nothing half-written is left");
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
    // Unknown free space: saved (the drive can't be asked, e.g. a network share).
    let store = LocalSnapshotStore::open(dir.path(), ROOMY)?.keeping_free(5 << 30, |_| None);
    store.save(&snap("C:", 300)?)?;
    Ok(())
}

#[test]
fn every_volumes_snapshots_can_be_listed_newest_first() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let store = LocalSnapshotStore::open(dir.path(), ROOMY)?;
    store.save(&snap("C:", 100)?)?;
    store.save(&snap(r"D:\Projects", 300)?)?;
    store.save(&snap("C:", 200)?)?;
    let all: Vec<(String, u64)> = store
        .list_all()?
        .into_iter()
        .map(|i| (i.volume, i.taken_at))
        .collect();
    assert_eq!(
        all,
        [
            (r"D:\Projects".into(), 300),
            ("C:".into(), 200),
            ("C:".into(), 100)
        ]
    );
    Ok(())
}

#[test]
fn a_volume_is_the_same_whatever_its_letter_case() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let store = LocalSnapshotStore::open(
        dir.path(),
        Retention {
            per_volume: 1,
            ..ROOMY
        },
    )?;
    store.save(&snap("d:", 100)?)?;
    store.save(&snap("D:", 200)?)?;
    assert_eq!(
        times(&store, "D:")?,
        [200],
        "the older one counts against the same Retention"
    );
    Ok(())
}

#[test]
fn the_newest_snapshot_can_carry_a_note_for_the_next_scan() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = tempfile::tempdir()?;
    let store = LocalSnapshotStore::open(dir.path(), Retention::default())?;
    let first = store.save(&snap("D:", 100)?)?;
    assert_eq!(store.note(&first), None);
    store.set_note(&first, b"go on from here")?;
    assert_eq!(store.note(&first).as_deref(), Some(&b"go on from here"[..]));
    assert_eq!(store.list("D:")?.len(), 1, "a note is no Snapshot");
    let pinned = store.set_pinned(&first, true)?;
    assert!(store.note(&pinned).is_some());

    // It is about one Snapshot only.
    let other = store.save(&snap("C:", 100)?)?;
    let second = store.save(&snap("D:", 200)?)?;
    assert_eq!(store.note(&second), None);
    assert_eq!(store.note(&other), None);
    store.set_note(&second, b"later")?;
    assert_eq!(store.note(&second).as_deref(), Some(&b"later"[..]));
    assert_eq!(store.note(&pinned), None);

    // A damaged one counts as none.
    for f in std::fs::read_dir(dir.path())? {
        let f = f?.path();
        if f.extension().is_some_and(|e| e == "note") {
            let mut b = std::fs::read(&f)?;
            let mid = b.len() - 6;
            b[mid] ^= 0x10;
            std::fs::write(&f, b)?;
        }
    }
    assert_eq!(store.note(&second), None);
    Ok(())
}

#[test]
fn by_default_a_scan_and_the_one_before_it_are_kept() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let store = LocalSnapshotStore::open(dir.path(), Retention::default())?;
    for t in 1..=4 {
        store.save(&snap("C:", t)?)?;
        store.save(&snap("D:", t)?)?;
    }
    assert_eq!(times(&store, "C:")?, [4, 3]);
    assert_eq!(times(&store, "D:")?, [4, 3]);
    Ok(())
}
