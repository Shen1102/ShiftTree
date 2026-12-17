//! Admin-only: prints what the MFT says, and what Fast Scan makes of it, for the
//! files under a folder.
//!   cargo run -p scan-ntfs --release --example fast_diag -- D:\ShiftTree\crates
use std::path::Path;

use ntfs_ng::files::{FileOptions, Files, file_flags};
use ntfs_ng::index::NONE;
use ntfs_ng::scan::Scan;
use ntfs_ng::source::{Device, DeviceOptions};
use ntfs_ng::volume::Volume;
use shifttree_core::SizeKind;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::args().nth(1).ok_or("give a folder")?;
    let volume = &folder[..2];
    let dev = Device::open(
        format!(r"\\.\{volume}"),
        DeviceOptions {
            unbuffered: true,
            ..Default::default()
        },
    )?;
    let vol = Volume::open(dev)?;
    let mft = vol.mft();
    let files = Files::scan(&Scan::new(mft), mft.records(), FileOptions::LIVE)?;
    let parents = files.parents(8);
    let want = folder[2..].trim_start_matches('\\').to_lowercase();
    println!("== What ntfs-ng reads ==");
    let mut shown = 0;
    for (id, link) in files.table.links() {
        let dir = parents[id as usize];
        if dir == NONE || link.alias {
            continue;
        }
        let p = files.index.path(dir, '\\').to_string();
        if !p.to_lowercase().contains(&want) {
            continue;
        }
        let Some(f) = files.table.file(link.file) else {
            continue;
        };
        println!(
            "{p}\\{}  flags {:#06x} attrs {:#010x} size {} allocated {}",
            link.name, f.flags, f.attributes, f.size, f.allocated
        );
        shown += 1;
        if shown >= 25 {
            break;
        }
    }
    let (mut nonres, mut zero, mut cloud) = (0u64, 0u64, 0u64);
    for (_, f) in files.table.files() {
        if f.flags & file_flags::NON_RESIDENT != 0 && !f.is_directory() {
            nonres += 1;
            zero += u64::from(f.allocated == 0);
            cloud += u64::from(f.attributes & (0x1000 | 0x40000 | 0x40_0000) != 0);
        }
    }
    println!("non-resident files {nonres}: allocated 0 in {zero}, offline/recall bits in {cloud}");

    println!("== What Fast Scan puts in the Tree ==");
    let r = scan_ntfs::fast_scan(Path::new(&format!("{volume}\\")), &Default::default())?;
    let t = &r.tree;
    let mut id = t.root();
    for part in folder[3..].split('\\').filter(|s| !s.is_empty()) {
        id = t.child_named(id, part).ok_or("folder not in Tree")?;
    }
    for c in t.children(id).take(25) {
        println!(
            "{}  logical {} on disk {} cloud {}",
            t.name(c),
            t.size(c, SizeKind::Logical),
            t.size(c, SizeKind::OnDisk),
            t.is_cloud_placeholder(c)
        );
    }
    Ok(())
}
