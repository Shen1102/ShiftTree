//! Times a full Walk Scan against an Instant Rescan of the same place, and compares them.
//!   cargo run --release -p scan-walk --example rescan -- D:\
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use scan_walk::collect::{Changed, collect};
    use scan_walk::update::{Position, apply, update};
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
    // As after a Fast Scan, but without admin rights, so a closed folder may stop it.
    let t = Instant::now();
    let halves = collect(&root, &at, old.len() / 20, &opts).and_then(|c| {
        let bytes = c.to_bytes();
        println!(
            "in halves: collected {:>7.2?}  {} folders, {} KB, {} known open files",
            t.elapsed(),
            c.len(),
            bytes.len() / 1024,
            at.to_bytes().len() / 32
        );
        let c = Changed::from_bytes(&bytes)
            .ok_or("damaged")
            .map_err(|e| scan_walk::update::UpdateError::NeedsFullScan(e.into()))?;
        apply(&old, &root, c, &opts)
    });
    println!("in halves      {:>7.2?}", t.elapsed());
    let full = walk(&root, &opts)?.tree;
    let total = |t: &shifttree_core::Tree| (t.len(), t.size(t.root(), SizeKind::OnDisk));
    println!(
        "now {:?}, full scan again {:?}",
        total(&now.tree),
        total(&full)
    );
    let differs = |t: &shifttree_core::Tree| {
        let c = shifttree_core::compare(t, &full);
        for ch in c.changes().iter().take(8) {
            println!("  differs: {} {} -> {}", ch.path, ch.old, ch.new);
        }
    };
    differs(&now.tree);
    match &halves {
        Ok(h) => {
            println!("in halves {:?}", total(&h.tree));
            differs(&h.tree);
        }
        Err(e) => println!("in halves: {e}"),
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
