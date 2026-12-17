// Shared helpers; included with `mod common;` by each test file.
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

/// A temporary folder on D: (under target/), not %TEMP% on the nearly full C:.
pub fn temp_root() -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace = crate_dir
        .parent()
        .and_then(Path::parent)
        .ok_or("no workspace dir")?;
    let base = workspace.join("target").join("test-tmp");
    std::fs::create_dir_all(&base)?;
    Ok(tempfile::tempdir_in(base)?)
}

pub fn write(path: &Path, bytes: usize) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    // Varied content so it does not compress unless a test asks for that.
    let data: Vec<u8> = (0..bytes).map(|i| (i * 7919 % 251) as u8).collect();
    std::fs::write(path, data)?;
    Ok(())
}

/// The Volume's cluster size, read independently from WMI.
pub fn cluster_size(path: &Path) -> Result<u64, Box<dyn std::error::Error>> {
    let drive = path
        .to_str()
        .ok_or("path")?
        .get(..2)
        .ok_or("no drive letter")?
        .to_string();
    let filter = format!("DriveLetter='{drive}'");
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(Get-CimInstance Win32_Volume -Filter \"{filter}\").BlockSize"),
        ])
        .output()?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().parse()?)
}

pub fn round_up(bytes: u64, cluster: u64) -> u64 {
    bytes.div_ceil(cluster) * cluster
}

pub fn run(cmd: &str, args: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let out = Command::new(cmd).args(args).output()?;
    if !out.status.success() {
        return Err(format!(
            "{cmd} {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(())
}
