//! How long finding duplicates takes on a real folder (only reads files):
//! `cargo run --release -p dupes --example speed -- D:\`
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args().nth(1).unwrap_or_else(|| r"D:\".into());
    let t0 = Instant::now();
    let tree = scan_walk::walk(
        std::path::Path::new(&root),
        &scan_walk::WalkOptions::default(),
    )?
    .tree;
    println!("scan: {} entries in {:?}", tree.len(), t0.elapsed());
    let t1 = Instant::now();
    let candidates: usize = dupes::same_size(&tree, 1 << 20).iter().map(Vec::len).sum();
    println!("candidates: {candidates} files in {:?}", t1.elapsed());
    let cancel = AtomicBool::new(false);
    let known = dupes::Fingerprints::default();
    let opts = dupes::Options {
        min_size: 1 << 20,
        cancel: &cancel,
        known: &known,
    };
    let t2 = Instant::now();
    let groups = dupes::find(&tree, &opts, &mut |_, _| {});
    let wasted: u64 = groups.iter().map(dupes::DupGroup::wasted).sum();
    println!(
        "probable: {} groups, {} MiB wasted, in {:?}",
        groups.len(),
        wasted >> 20,
        t2.elapsed()
    );
    let t = Instant::now();
    let again = dupes::find(&tree, &opts, &mut |_, _| {});
    println!("again: {} groups in {:?}", again.len(), t.elapsed());
    let t3 = Instant::now();
    let mut sure = 0u64;
    for g in groups.iter().take(20) {
        sure += dupes::confirm(&tree, g)
            .iter()
            .map(dupes::DupGroup::wasted)
            .sum::<u64>();
    }
    let top: u64 = groups.iter().take(20).map(dupes::DupGroup::wasted).sum();
    println!(
        "top 20 confirmed: {} of {} MiB, in {:?}",
        sure >> 20,
        top >> 20,
        t3.elapsed()
    );
    for g in groups.iter().take(5) {
        println!(
            "  {} MiB x{}: {}",
            g.size >> 20,
            g.files.len(),
            tree.path(g.files[0])
        );
    }
    Ok(())
}
