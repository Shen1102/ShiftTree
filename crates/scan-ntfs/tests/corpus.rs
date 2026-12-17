//! F2: Fast Scan of realistic generated `$MFT`s (deleted, damaged, orphaned,
//! hardlinked, overflowing and metadata records), checked against the generator's
//! record of what it wrote. No admin needed.

use ntfs_ng::mft::Mft;
use ntfs_ng::testing::corpus::{self, CorpusConfig, Truth, TruthFile};
use ntfs_ng::value::Namespace;
use scan_ntfs::{FastOptions, scan_mft};
use shifttree_core::{EntryId, SizeKind, Tree};

const EXTEND: u64 = 11;

fn corpus(records: u64) -> Result<(Tree, u64, Truth), Box<dyn std::error::Error>> {
    let (bytes, truth) = corpus::mft(&CorpusConfig::realistic(records));
    let mft = Mft::from_file(bytes)?;
    let r = scan_mft(&mft, "T:", &FastOptions::default(), None, &mut |_| {})?;
    Ok((r.tree, r.damaged, truth))
}

/// Files a user would see: in use, past the metadata records, not inside `$Extend`.
fn user_files(truth: &Truth) -> impl Iterator<Item = &TruthFile> {
    truth.files.iter().filter(|f| {
        f.in_use && f.reference.record >= 16 && f.names.iter().all(|n| n.parent.record != EXTEND)
    })
}

/// A file's names minus DOS aliases (a DOS name beside a long name in the same folder).
fn shown_names(f: &TruthFile) -> usize {
    f.names
        .iter()
        .filter(|n| {
            !(n.namespace == Namespace::Dos
                && f.names
                    .iter()
                    .any(|o| o.namespace != Namespace::Dos && o.parent == n.parent))
        })
        .count()
}

fn all_entries(t: &Tree) -> Vec<EntryId> {
    let mut out = vec![t.root()];
    let mut i = 0;
    while i < out.len() {
        out.extend(t.children(out[i]));
        i += 1;
    }
    out
}

#[test]
fn every_live_file_is_counted_once_and_nothing_else() -> Result<(), Box<dyn std::error::Error>> {
    let (t, _, truth) = corpus(200_000)?;
    let files: Vec<&TruthFile> = user_files(&truth).filter(|f| shown_names(f) > 0).collect();
    let expected_bytes: u64 = files.iter().map(|f| f.size).sum();
    let expected_names: usize = files.iter().map(|f| shown_names(f)).sum();
    assert!(
        files.iter().any(|f| shown_names(f) > 1),
        "the corpus has hardlinks"
    );

    assert_eq!(
        t.size(t.root(), SizeKind::Logical),
        expected_bytes,
        "each file's size once, hardlinks included"
    );
    assert_eq!(
        t.file_count(t.root()) as usize,
        files.len(),
        "a hardlinked file counts as one file"
    );
    let shown = all_entries(&t)
        .into_iter()
        .filter(|&id| t.kind(id) == shifttree_core::EntryKind::File)
        .count();
    assert_eq!(shown, expected_names, "but every one of its names is shown");
    Ok(())
}

#[test]
fn damaged_records_are_skipped_and_counted() -> Result<(), Box<dyn std::error::Error>> {
    let (t, damaged, truth) = corpus(200_000)?;
    assert!(!truth.damaged.is_empty());
    assert_eq!(damaged, truth.damaged.len() as u64);
    // A damaged record can't be placed, so the whole Volume is marked Incomplete.
    assert!(t.is_incomplete(t.root()));
    assert!(!t.is_unreadable(t.root()));
    Ok(())
}

#[test]
fn windows_metadata_never_appears() -> Result<(), Box<dyn std::error::Error>> {
    let (t, _, _) = corpus(50_000)?;
    for id in all_entries(&t) {
        let n = t.name(id);
        assert!(
            ![
                "$MFT",
                "$LogFile",
                "$Extend",
                "$Quota",
                "$ObjId",
                "$Reparse",
                "$RmMetadata",
                "$UpCase"
            ]
            .contains(&n),
            "{} is shown",
            t.path(id)
        );
    }
    Ok(())
}

#[test]
fn files_whose_folder_is_gone_are_kept_under_orphaned_files()
-> Result<(), Box<dyn std::error::Error>> {
    let (t, _, truth) = corpus(200_000)?;
    let live_dirs: std::collections::HashSet<_> = truth
        .directories
        .iter()
        .filter(|d| d.in_use)
        .map(|d| d.reference)
        .collect();
    let homeless = user_files(&truth)
        .flat_map(|f| f.names.iter())
        .filter(|n| n.namespace != Namespace::Dos && !live_dirs.contains(&n.parent))
        .count();
    let orphans = t.child_named(t.root(), shifttree_core::ORPHANS);
    match orphans {
        Some(o) => assert!(t.file_count(o) as usize >= homeless),
        None => assert_eq!(homeless, 0),
    }
    Ok(())
}

#[test]
fn a_big_table_is_read_quickly() -> Result<(), Box<dyn std::error::Error>> {
    let (bytes, _) = corpus::mft(&CorpusConfig::realistic(1_000_000));
    let mft = Mft::from_file(bytes)?;
    let started = std::time::Instant::now();
    let r = scan_mft(&mft, "T:", &FastOptions::default(), None, &mut |_| {})?;
    let took = started.elapsed();
    assert!(r.tree.len() > 500_000);
    // Generous bound for debug builds; release is far faster.
    assert!(took.as_secs() < 60, "1M records took {took:?}");
    Ok(())
}
