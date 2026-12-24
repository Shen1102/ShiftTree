//! Times a full Walk Scan against an Instant Rescan of the same place, and compares them.
//!   cargo run --release -p scan-walk --example rescan -- D:\
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use scan_walk::update::{Position, update};
    use scan_walk::{WalkOptions, walk};
    use shifttree_core::SizeKind;
    use std::time::Instant;

    let root = std::path::PathBuf::from(std::env::args().nth(1).ok_or("which folder?")?);
    let opts = WalkOptions::default();
    let at = Position::now(&root).ok_or("no change journal here")?;
    let t = Instant::now();
    let old = walk(&root, &opts)?.tree;
    println!("full scan      {:>7.2?}  {} items", t.elapsed(), old.len());
    let t = Instant::now();
    let now = update(&old, &root, &at, &opts)?;
    println!(
        "instant rescan {:>7.2?}  {} folders read again",
        t.elapsed(),
        now.folders
    );
    let full = walk(&root, &opts)?.tree;
    let total = |t: &shifttree_core::Tree| (t.len(), t.size(t.root(), SizeKind::OnDisk));
    println!(
        "now {:?}, full scan again {:?}",
        total(&now.tree),
        total(&full)
    );
    let c = shifttree_core::compare(&now.tree, &full);
    for ch in c.changes().iter().take(5) {
        println!("  differs: {} {} -> {}", ch.path, ch.old, ch.new);
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
