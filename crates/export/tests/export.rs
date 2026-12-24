//! What an export of a Scan says.

use export::{Format, Options, Written, write, write_file};
use shifttree_core::{EntryId, EntryKind, RawEntry, Tree, TreeBuilder};

fn opts(format: Format) -> Options {
    Options {
        format,
        min_size: 0,
        folders_only: false,
        scanned_at: Some(951_782_400), // 2000-02-29 00:00:00
    }
}

/// `D:` with a folder `a, b` (a 3000-byte file and a hardlink), a 5-byte file with an
/// awkward name, and an online-only one.
fn tree() -> Tree {
    let mut b = TreeBuilder::new("D:", 1);
    let file = |key, parent, name: &str, on_disk, logical| RawEntry {
        key,
        parent,
        name: name.into(),
        kind: EntryKind::File,
        on_disk,
        logical,
        ..RawEntry::default()
    };
    b.push(RawEntry {
        key: 2,
        parent: 1,
        name: "a, b".into(),
        kind: EntryKind::Folder,
        ..RawEntry::default()
    });
    b.push(RawEntry {
        modified: 1_798_081_445, // 2026-12-24 03:04:05
        hardlink: Some(9),
        ..file(3, 2, "big.bin", 4096, 3000)
    });
    b.push(RawEntry {
        hardlink: Some(9),
        ..file(4, 2, "same.bin", 4096, 3000)
    });
    b.push(file(5, 1, "ü \"q\".txt", 0, 5));
    b.push(RawEntry {
        cloud_placeholder: true,
        ..file(6, 1, "online.mkv", 0, 2000)
    });
    b.finish().unwrap_or_else(|e| unreachable!("{e}"))
}

fn text(t: &Tree, from: EntryId, o: &Options) -> (String, Written) {
    let mut out = Vec::new();
    let w = write(t, from, o, &mut out).unwrap_or_else(|e| unreachable!("{e}"));
    (
        String::from_utf8(out).unwrap_or_else(|e| unreachable!("{e}")),
        w,
    )
}

#[test]
fn csv_opens_in_a_spreadsheet() {
    let t = tree();
    let (csv, w) = text(&t, t.root(), &opts(Format::Csv));
    let mut lines: Vec<&str> = csv.split("\r\n").collect();
    assert_eq!(
        lines[0],
        "\u{FEFF}Path,Type,Size on disk (bytes),Logical size (bytes),Files,Modified (UTC),Notes"
    );
    assert_eq!(lines.pop(), Some(""), "ends with a line break");
    assert_eq!(lines.len(), 7);
    assert!(lines[1].starts_with("D:,folder,4096,"), "{}", lines[1]);
    assert_eq!(
        lines[3],
        "\"D:\\a, b\\big.bin\",file,4096,3000,1,2026-12-24 03:04:05,"
    );
    assert!(lines[2].starts_with("\"D:\\a, b\",folder,"));
    assert!(
        lines[4].ends_with("hardlink counted elsewhere"),
        "{}",
        lines[4]
    );
    assert!(csv.contains("\r\n\"D:\\ü \"\"q\"\".txt\",file,0,5,1,,\r\n"));
    assert!(csv.contains("D:\\online.mkv,file,0,2000,1,,online only"));
    assert_eq!((w.items, w.left_out), (6, 0));
}

#[test]
fn json_can_be_read_back() {
    let t = tree();
    let (json, _) = text(&t, t.root(), &opts(Format::Json));
    let v: serde_json::Value =
        serde_json::from_str(&json).unwrap_or_else(|e| unreachable!("{e}: {json}"));
    assert_eq!(v["path"], "D:");
    assert_eq!(v["scannedAt"], "2000-02-29T00:00:00Z");
    assert_eq!(v["leftOut"], 0);
    let items = v["items"].as_array().map_or(&[][..], Vec::as_slice);
    assert_eq!(items.len(), 6);
    assert_eq!(items[2]["path"], "D:\\a, b\\big.bin");
    assert_eq!(items[2]["modified"], "2026-12-24T03:04:05Z");
    assert_eq!(
        (&items[2]["onDisk"], &items[2]["logical"]),
        (&4096.into(), &3000.into())
    );
    assert!(items[0]["type"] == "folder" && items[0]["files"].is_u64());
    assert!(
        items
            .iter()
            .any(|i| i["path"] == "D:\\ü \"q\".txt" && i["modified"].is_null())
    );
}

#[test]
fn small_items_and_files_can_be_left_out() {
    let t = tree();
    let small = Options {
        min_size: 2500,
        ..opts(Format::Csv)
    };
    let (csv, w) = text(&t, t.root(), &small);
    assert!(!csv.contains("online") && !csv.contains(".txt") && csv.contains("big.bin"));
    assert_eq!(w.items + w.left_out, 6);
    // Another name of a hardlinked file adds nothing, so it counts as 0 bytes.
    assert_eq!(w.left_out, 3);
    let folders = Options {
        folders_only: true,
        ..opts(Format::Json)
    };
    let (json, w) = text(&t, t.root(), &folders);
    assert_eq!((w.items, w.left_out), (2, 4));
    assert!(!json.contains("\"file\""));
}

#[test]
fn one_folder_can_be_exported_alone() {
    let t = tree();
    let Some(a) = t.child_named(t.root(), "a, b") else {
        unreachable!()
    };
    let none = Options {
        min_size: u64::MAX,
        ..opts(Format::Csv)
    };
    let (csv, w) = text(&t, a, &none);
    assert_eq!((w.items, w.left_out), (1, 2), "the folder itself always is");
    assert!(csv.contains("\r\n\"D:\\a, b\",folder,"));
    let (csv, _) = text(&t, a, &opts(Format::Csv));
    assert!(csv.contains("\"D:\\a, b\\same.bin\"") && !csv.contains("online"));
}

#[test]
fn a_file_is_replaced_only_by_a_complete_one() {
    let dir =
        tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap_or_else(|e| unreachable!("{e}"));
    let t = tree();
    let to = dir.path().join("out.csv");
    std::fs::write(&to, "old").unwrap_or_else(|e| unreachable!("{e}"));
    assert!(write_file(&t, t.root(), &opts(Format::Csv), &to).is_ok());
    let new = std::fs::read_to_string(&to).unwrap_or_default();
    assert_eq!(new, text(&t, t.root(), &opts(Format::Csv)).0);
    // A folder is in the way, so it fails, and leaves nothing half-done.
    let blocked = dir.path().join("folder");
    std::fs::create_dir(&blocked).unwrap_or_else(|e| unreachable!("{e}"));
    assert!(write_file(&t, t.root(), &opts(Format::Csv), &blocked).is_err());
    let left = std::fs::read_dir(dir.path()).map_or(0, Iterator::count);
    assert_eq!(left, 2);
}
