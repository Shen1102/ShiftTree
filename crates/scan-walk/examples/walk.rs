//! Walk-scans a folder and prints totals: `cargo run --release -p scan-walk --example walk -- D:\`

use std::time::Instant;

use scan_walk::{WalkOptions, walk};
use shifttree_core::SizeKind;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let started = Instant::now();
    let result = walk(std::path::Path::new(&root), &WalkOptions::default())?;
    let t = &result.tree;
    let gib = |b: u64| b as f64 / (1u64 << 30) as f64;
    println!(
        "{root}: {} entries, {} files in {:.2?}",
        t.len(),
        t.file_count(t.root()),
        started.elapsed()
    );
    println!(
        "  size on disk {:.2} GiB, logical {:.2} GiB",
        gib(t.size(t.root(), SizeKind::OnDisk)),
        gib(t.size(t.root(), SizeKind::Logical))
    );
    println!(
        "  {} folders skipped (access denied etc.)",
        result.skipped.len()
    );
    for c in t.children(t.root()).take(5) {
        println!(
            "  {:>8.2} GiB  {}",
            gib(t.size(c, SizeKind::OnDisk)),
            t.name(c)
        );
    }
    Ok(())
}
