//! Splits the hand-off cost: Snapshot write, read.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .unwrap_or_else(|| r"C:\Windows".into());
    let tree = scan_walk::walk(root.as_ref(), &scan_walk::WalkOptions::default())?.tree;
    let t = std::time::Instant::now();
    let mut bytes = Vec::new();
    shifttree_core::Snapshot { taken_at: 0, tree }.write_to(&mut bytes)?;
    let w = t.elapsed();
    let t = std::time::Instant::now();
    let back = shifttree_core::Snapshot::read_from(&mut bytes.as_slice())?;
    println!(
        "write {:.2} s, read {:.2} s, {} MB, {} entries",
        w.as_secs_f64(),
        t.elapsed().as_secs_f64(),
        bytes.len() >> 20,
        back.tree.len()
    );
    Ok(())
}
