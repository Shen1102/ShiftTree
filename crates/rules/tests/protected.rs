//! 3.6: protected paths, by name only (made-up Windows folders, no filesystem).

use std::path::{Path, PathBuf};

use rules::{Places, Protected, Verdict};

/// A made-up computer: Windows on C:, one profile "Shen" whose Documents folder was
/// moved to D:\Docs\Mine, drives C: and D:, ShiftTree installed on D:.
fn places() -> Places {
    let p = PathBuf::from;
    Places {
        windows: p(r"C:\Windows"),
        program_files: vec![p(r"C:\Program Files"), p(r"C:\Program Files (x86)")],
        program_data: p(r"C:\ProgramData"),
        users: p(r"C:\Users"),
        profiles: vec![p(r"C:\Users\Shen"), p(r"C:\Users\Public")],
        moved: vec![
            (p(r"D:\Docs\Mine"), "Documents".into()),
            (p(r"C:\Users\Shen\OneDrive"), "OneDrive".into()),
        ],
        drives: vec!['C', 'D'],
        own: vec![
            (p(r"D:\Apps\ShiftTree"), "ShiftTree's install folder".into()),
            (p(r"D:\ShiftTreeData"), "ShiftTree's data folder".into()),
        ],
        local_hosts: vec!["localhost".into(), "127.0.0.1".into(), "MYPC".into()],
    }
}

fn verdict(path: &str) -> Verdict {
    Protected::new(&places()).verdict(Path::new(path))
}

fn forbidden(path: &str, reason: &str) {
    match verdict(path) {
        Verdict::Forbidden(r) => assert!(r.contains(reason), "{path}: {r:?} lacks {reason:?}"),
        v => unreachable!("{path}: {v:?}, expected Forbidden"),
    }
}

fn caution(path: &str, reason: &str) {
    match verdict(path) {
        Verdict::Caution(r) => assert!(r.contains(reason), "{path}: {r:?} lacks {reason:?}"),
        v => unreachable!("{path}: {v:?}, expected Caution"),
    }
}

fn allowed(path: &str) {
    assert_eq!(verdict(path), Verdict::Allowed, "{path}");
}

#[test]
fn t1_whole_trees_are_forbidden_with_everything_inside() {
    forbidden(r"C:\Windows", "Windows");
    forbidden(r"C:\Windows\System32\drivers\etc\hosts", "Windows");
    for d in ["C", "D"] {
        forbidden(
            &format!(r"{d}:\System Volume Information"),
            "System Volume Information",
        );
        forbidden(
            &format!(r"{d}:\System Volume Information\x"),
            "System Volume Information",
        );
        forbidden(
            &format!(r"{d}:\$Recycle.Bin\S-1-5-21\$R1.txt"),
            "Recycle Bin",
        );
        forbidden(&format!(r"{d}:\Recovery\WindowsRE"), "recovery");
        forbidden(&format!(r"{d}:\pagefile.sys"), "page file");
        forbidden(&format!(r"{d}:\hiberfil.sys"), "hibernation");
        forbidden(&format!(r"{d}:\swapfile.sys"), "swap file");
    }
    forbidden(r"C:\Program Files\WindowsApps\Some.App_1.0", "Store apps");
    forbidden(
        r"D:\Apps\ShiftTree\shifttree.exe",
        "ShiftTree's install folder",
    );
    forbidden(
        r"D:\ShiftTreeData\snapshots\1.snap",
        "ShiftTree's data folder",
    );
}

#[test]
fn t1_exact_folders_are_forbidden_but_their_contents_are_not() {
    forbidden(r"D:\", "drive D:");
    forbidden(r"C:\Users", "Users folder");
    forbidden(r"C:\Users\Shen", "profile folder for Shen");
    forbidden(r"C:\Users\Public", "profile folder for Public");
    for f in [
        "Desktop",
        "Documents",
        "Downloads",
        "Pictures",
        "Music",
        "Videos",
    ] {
        forbidden(
            &format!(r"C:\Users\Shen\{f}"),
            &format!("Shen's {f} folder"),
        );
        allowed(&format!(r"C:\Users\Shen\{f}\old stuff"));
    }
    forbidden(r"C:\Users\Shen\AppData", "Shen's AppData folder");
    forbidden(r"C:\Users\Shen\AppData\Local", "Shen's AppData");
    forbidden(r"C:\Users\Shen\AppData\Roaming", "Shen's AppData");
    // Moved folders are protected where they are now.
    forbidden(r"D:\Docs\Mine", "your Documents folder");
    allowed(r"D:\Docs\Mine\essay.docx");
    forbidden(r"C:\Users\Shen\OneDrive", "your OneDrive folder");
    forbidden(r"C:\Program Files", "Program Files");
    forbidden(r"C:\Program Files (x86)", "Program Files");
    forbidden(r"C:\ProgramData", "ProgramData");
    allowed(r"D:\Games\old");
    allowed(r"C:\Users\Shen\Downloads\setup.exe");
}

#[test]
fn t1_installed_programs_need_caution() {
    caution(r"C:\Program Files\SomeApp\app.exe", "uninstall");
    caution(r"C:\Program Files (x86)\Steam\steamapps", "uninstall");
    caution(r"C:\ProgramData\Vendor", "uninstall");
    caution(r"C:\Users\Shen\AppData\Local\SomeApp", "uninstall");
    caution(r"C:\Users\Shen\AppData\Roaming\SomeApp", "uninstall");
    caution(r"C:\Users\Shen\AppData\LocalLow\Game", "uninstall");
}

#[test]
fn t2_a_folder_containing_a_forbidden_path_is_forbidden() {
    forbidden(r"C:\Users", "Users folder");
    forbidden(r"D:\Docs", "contains your Documents folder");
    forbidden(r"D:\Apps", "contains ShiftTree's install folder");
    caution(r"C:\Program Files\SomeApp", "uninstall");
    allowed(r"D:\Games\old");
    allowed(r"D:\Docs2");
}

#[test]
fn t3_every_spelling_gets_the_same_verdict() {
    let spellings = [
        r"C:\Windows\System32",
        r"c:\windows\system32",
        r"C:/Windows/System32",
        r"C:\Windows\System32\",
        r"C:\Windows\\System32",
        r"\\?\C:\Windows\System32",
        r"\\.\C:\Windows\System32",
        r"C:\Windows\.\System32",
        r"C:\Users\..\Windows\System32",
        r"C:\Windows.\System32",
        r"C:\Windows \System32 ",
        r"C:\Windows::$INDEX_ALLOCATION\System32",
        r"\\localhost\C$\Windows\System32",
        r"\\127.0.0.1\c$\Windows\System32",
        r"\\?\UNC\MYPC\C$\Windows\System32",
    ];
    for s in spellings {
        forbidden(s, "Windows");
    }
    // A protected folder's own spellings.
    for s in [
        r"c:\users\shen\documents\",
        r"C:/Users/Shen/Documents",
        r"\\?\C:\USERS\SHEN\DOCUMENTS",
    ] {
        forbidden(s, "Documents folder");
    }
    // `..` cannot climb out of an allowed path into a protected one.
    forbidden(r"C:\Games\..\..\Windows", "Windows");
    forbidden(r"D:\Games\..", "drive D:");
}

#[test]
fn t3_paths_that_cannot_be_checked_need_caution() {
    caution(r"Windows\System32", "couldn't check");
    caution(r"C:Windows", "couldn't check");
    caution(
        r"\\?\Volume{12345678-0000-0000-0000-000000000000}\Windows",
        "couldn't check",
    );
    caution(r"\\fileserver\D$\x", "couldn't check");
    allowed(r"\\fileserver\share\old");
}
