//! F1: Fast Scan of small NTFS volumes built in memory (no admin needed).
//! Expected sizes are worked out by hand for 4 KiB clusters.

use ntfs_ng::testing::image::{Content, FileSpec, ImageBuilder, ImageConfig, ROOT};
use scan_ntfs::{FastOptions, scan_volume};
use shifttree_core::{EntryId, SizeKind, Tree};

const KIB: u64 = 1024;

fn scan(builder: &ImageBuilder) -> Result<Tree, Box<dyn std::error::Error>> {
    let image = builder.build();
    Ok(scan_volume(image.bytes, "T:", &FastOptions::default())?.tree)
}

fn at(t: &Tree, path: &str) -> Result<EntryId, String> {
    let mut id = t.root();
    for part in path.split('\\') {
        id = t
            .child_named(id, part)
            .ok_or_else(|| format!("{path}: no {part}"))?;
    }
    Ok(id)
}

fn sizes(t: &Tree, path: &str) -> Result<(u64, u64), String> {
    let id = at(t, path)?;
    Ok((t.size(id, SizeKind::Logical), t.size(id, SizeKind::OnDisk)))
}

/// Bytes that do not compress (a simple pseudo-random sequence).
fn noise(len: usize) -> Vec<u8> {
    let mut x: u32 = 0x1234_5678;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

#[test]
fn folders_and_files_appear_where_they_are() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = ImageBuilder::new(ImageConfig::default());
    let games = b.add(FileSpec::directory("Games", ROOT));
    let saves = b.add(FileSpec::directory("Saves", games));
    b.add(FileSpec::file(
        "one.sav",
        saves,
        Content::Contiguous(vec![1; 5000]),
    ));
    b.add(FileSpec::file(
        "readme.txt",
        ROOT,
        Content::Resident(b"hi".to_vec()),
    ));
    let t = scan(&b)?;

    assert_eq!(t.name(t.root()), "T:");
    let names: Vec<&str> = t.children(t.root()).map(|c| t.name(c)).collect();
    assert_eq!(names, ["Games", "readme.txt"], "largest first");
    assert_eq!(t.file_count(t.root()), 2);
    assert_eq!(
        t.path(at(&t, r"Games\Saves\one.sav")?),
        r"T:\Games\Saves\one.sav"
    );
    assert_eq!(sizes(&t, "Games")?, (5000, 8 * KIB), "folders roll up");
    Ok(())
}

#[test]
fn each_kind_of_storage_gets_the_space_it_really_uses() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = ImageBuilder::new(ImageConfig::default());
    b.add(FileSpec::file("empty", ROOT, Content::Empty));
    b.add(FileSpec::file(
        "inside-the-mft",
        ROOT,
        Content::Resident(vec![7; 300]),
    ));
    b.add(FileSpec::file(
        "contiguous",
        ROOT,
        Content::Contiguous(vec![1; 10_000]),
    ));
    b.add(FileSpec::file(
        "fragmented",
        ROOT,
        Content::Fragmented(vec![2; 20_000], 3),
    ));
    b.add(FileSpec::file(
        "sparse",
        ROOT,
        Content::Sparse {
            len: 1 << 20,
            pieces: vec![(0, vec![3; 4096]), (512 * 1024, vec![4; 100])],
        },
    ));
    // One 64 KiB unit that shrinks to one cluster, then one that does not shrink at all.
    let mut packed = vec![b'z'; 65_536];
    packed.extend(noise(65_536));
    b.add(FileSpec::file(
        "compressed",
        ROOT,
        Content::Compressed(packed),
    ));
    let t = scan(&b)?;

    assert_eq!(sizes(&t, "empty")?, (0, 0));
    assert_eq!(
        sizes(&t, "inside-the-mft")?,
        (300, 0),
        "stored inside its MFT record: no clusters"
    );
    assert_eq!(sizes(&t, "contiguous")?, (10_000, 12 * KIB));
    assert_eq!(sizes(&t, "fragmented")?, (20_000, 20 * KIB));
    assert_eq!(
        sizes(&t, "sparse")?,
        (1 << 20, 8 * KIB),
        "only the two stored clusters"
    );
    assert_eq!(sizes(&t, "compressed")?, (131_072, 4 * KIB + 64 * KIB));
    Ok(())
}

#[test]
fn alternate_data_streams_are_not_counted() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = ImageBuilder::new(ImageConfig::default());
    let mut f = FileSpec::file("tagged.doc", ROOT, Content::Contiguous(vec![1; 4096]));
    f.streams.push((
        "Zone.Identifier".into(),
        Content::Contiguous(vec![9; 50_000]),
    ));
    b.add(f);
    let t = scan(&b)?;
    assert_eq!(
        sizes(&t, "tagged.doc")?,
        (4096, 4 * KIB),
        "ADR 0007: named streams excluded"
    );
    Ok(())
}

#[test]
fn deleted_files_are_not_shown() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = ImageBuilder::new(ImageConfig::default());
    let mut gone = FileSpec::file("gone.bin", ROOT, Content::Contiguous(vec![1; 8192]));
    gone.deleted = true;
    b.add(gone);
    b.add(FileSpec::file(
        "kept.bin",
        ROOT,
        Content::Contiguous(vec![1; 100]),
    ));
    let t = scan(&b)?;
    let names: Vec<&str> = t.children(t.root()).map(|c| t.name(c)).collect();
    assert_eq!(names, ["kept.bin"]);
    Ok(())
}

#[test]
fn a_file_continued_in_an_extension_record_has_its_full_size()
-> Result<(), Box<dyn std::error::Error>> {
    let mut b = ImageBuilder::new(ImageConfig::default());
    let mut big = FileSpec::file("overflowed.bin", ROOT, Content::Contiguous(vec![5; 40_000]));
    big.extension = true;
    b.add(big);
    let t = scan(&b)?;
    assert_eq!(sizes(&t, "overflowed.bin")?, (40_000, 40 * KIB));
    Ok(())
}

#[test]
fn windows_metadata_files_are_not_shown() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = ImageBuilder::new(ImageConfig::default());
    b.add(FileSpec::file(
        "a.txt",
        ROOT,
        Content::Resident(b"a".to_vec()),
    ));
    let t = scan(&b)?;
    assert!(
        t.children(t.root()).all(|c| !t.name(c).starts_with('$')),
        "no $MFT, $LogFile, ..."
    );
    assert!(
        t.children(t.root())
            .all(|c| t.name(c) != shifttree_core::ORPHANS)
    );
    Ok(())
}

#[test]
fn cancelling_stops_the_scan() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = ImageBuilder::new(ImageConfig::default());
    b.add(FileSpec::file("a.txt", ROOT, Content::Empty));
    let opts = FastOptions::default();
    opts.cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let r = scan_volume(b.build().bytes, "T:", &opts);
    assert!(
        matches!(r, Err(scan_ntfs::FastError::Cancelled)),
        "{:?}",
        r.map(|r| r.tree.len())
    );
    Ok(())
}

#[test]
fn something_that_is_not_ntfs_is_refused() {
    let r = scan_volume(vec![0u8; 1 << 20], "T:", &FastOptions::default());
    assert!(
        matches!(r, Err(scan_ntfs::FastError::NotNtfs(_))),
        "{:?}",
        r.map(|r| r.tree.len())
    );
}

#[test]
fn progress_counts_up_to_the_total_number_of_records() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = ImageBuilder::new(ImageConfig::default());
    b.add(FileSpec::file(
        "a.bin",
        ROOT,
        Content::Contiguous(vec![1; 9000]),
    ));
    let opts = FastOptions::default();
    scan_volume(b.build().bytes, "T:", &opts)?;
    let total = opts.total.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(total, ImageConfig::default().mft_records);
    assert_eq!(
        opts.progress.load(std::sync::atomic::Ordering::Relaxed),
        total
    );
    Ok(())
}

#[test]
fn an_undamaged_volume_is_complete() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = ImageBuilder::new(ImageConfig::default());
    let games = b.add(FileSpec::directory("Games", ROOT));
    b.add(FileSpec::file(
        "a.pak",
        games,
        Content::Contiguous(vec![1; 5000]),
    ));
    let t = scan(&b)?;
    assert!(!t.is_incomplete(t.root()));
    assert!(!t.is_incomplete(at(&t, "Games")?));
    Ok(())
}

#[test]
fn modified_times_come_from_standard_information() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = ImageBuilder::new(ImageConfig::default());
    let games = b.add(FileSpec::directory("Games", ROOT));
    b.add(FileSpec::file(
        "one.sav",
        games,
        Content::Contiguous(vec![1; 5000]),
    ));
    let t = scan(&b)?;
    // The test images stamp every file 0x01d9_0000_0001_0000 (FILETIME).
    assert_eq!(t.modified(at(&t, r"Games\one.sav")?), Some(1_669_292_798));
    assert_eq!(t.modified(at(&t, "Games")?), Some(1_669_292_798));
    Ok(())
}
