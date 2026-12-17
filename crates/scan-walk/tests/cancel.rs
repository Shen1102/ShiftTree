mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::{temp_root, write};
use scan_walk::{WalkError, WalkOptions, walk};

#[test]
fn a_cancelled_scan_stops_with_cancelled() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_root()?;
    write(&dir.path().join(r"a\b\c.bin"), 100)?;
    let opts = WalkOptions {
        cancel: Arc::new(AtomicBool::new(true)),
        ..WalkOptions::default()
    };
    assert!(matches!(walk(dir.path(), &opts), Err(WalkError::Cancelled)));
    Ok(())
}

#[test]
fn cancelling_from_another_thread_stops_a_large_scan_promptly()
-> Result<(), Box<dyn std::error::Error>> {
    let cancel = Arc::new(AtomicBool::new(false));
    let opts = WalkOptions {
        cancel: cancel.clone(),
        ..WalkOptions::default()
    };
    let flag = cancel.clone();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        flag.store(true, Ordering::Relaxed);
    });
    let started = Instant::now();
    // C:\Windows has well over 100k entries; a full Walk Scan takes seconds.
    let result = walk(std::path::Path::new(r"C:\Windows"), &opts);
    let took = started.elapsed();
    let _ = stopper.join();
    assert!(matches!(result, Err(WalkError::Cancelled)), "took {took:?}");
    assert!(took < Duration::from_secs(2), "took {took:?}");
    Ok(())
}
