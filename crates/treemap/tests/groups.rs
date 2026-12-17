//! T3: file-type colour groups.

use treemap::{Group, group_of};

#[test]
fn known_extensions_map_to_their_group_in_any_letter_case() {
    let cases = [
        ("movie.MKV", Group::Video),
        ("song.flac", Group::Audio),
        ("Photo.JPG", Group::Images),
        ("backup.7z", Group::Archives),
        ("Windows.vhdx", Group::DiskImages),
        ("steam.exe", Group::Programs),
        ("vcruntime140.DLL", Group::Programs),
        ("main.rs", Group::Code),
        ("index.ts", Group::Code),
        ("report.pdf", Group::Documents),
        ("notes.txt", Group::TextData),
        ("pak01_dir.vpk", Group::GameAssets),
        ("Content.uasset", Group::GameAssets),
        ("Data2.bdt", Group::GameAssets),
        ("pc_all.opt.starpak", Group::GameAssets),
        ("pagefile.sys", Group::System),
        ("hiberfil.sys", Group::System),
        ("storport.sys", Group::Programs),
        ("archive.tar.gz", Group::Archives),
    ];
    for (name, want) in cases {
        assert_eq!(group_of(name), want, "{name}");
    }
}

#[test]
fn names_without_a_real_extension_are_other() {
    for name in [
        "Makefile",
        ".gitignore",
        "trailing.",
        "weird.ext-that-nobody-uses",
        "",
    ] {
        assert_eq!(group_of(name), Group::Other, "{name:?}");
    }
}

#[test]
fn groups_have_stable_numbers_for_the_drawing_code() {
    assert_eq!(Group::Other as u8, 0);
    assert_eq!(Group::Unknown as u8, 12);
    assert_eq!(Group::ALL.len(), 13);
    for (i, g) in Group::ALL.iter().enumerate() {
        assert_eq!(*g as usize, i);
    }
}
