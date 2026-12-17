//! Times a Scan through the separate Scanner, as the app does it.
//!   cargo run --release -p shifttree-scan --example remote_scan -- D:\
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use shifttree_scan::client::{Launch, Scanner, Update};
    use shifttree_scan::protocol::Mode;
    use std::sync::atomic::AtomicBool;
    let root = std::env::args()
        .nth(1)
        .unwrap_or_else(|| r"C:\Windows".into());
    let exe = std::env::current_exe()?
        .parent()
        .and_then(|p| p.parent())
        .map(|d| d.join("shifttree-scan.exe"))
        .ok_or("no exe dir")?;
    let t = std::time::Instant::now();
    let mut listed_at = 0;
    let out = Scanner::start(&exe, Launch::Normal)?.scan(
        root.as_ref(),
        Mode::Walk,
        0,
        0,
        &AtomicBool::new(false),
        |u| {
            if let Update::Progress(p) = u {
                listed_at = p.elapsed_ms;
            }
        },
    )?;
    let tree = &out.tree;
    println!(
        "{root}: {} entries in {:.2} s (last progress at {:.2} s), {} skipped",
        tree.len(),
        t.elapsed().as_secs_f64(),
        listed_at as f64 / 1000.0,
        out.skipped_total
    );
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
