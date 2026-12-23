//! Saved scans (Snapshots, docs/adr/0006) and ShiftTree's data folder, where they and
//! the user's own `rules.toml` live.

use std::path::{Path, PathBuf};

use shifttree_core::{LocalSnapshotStore, Retention, SnapshotError};

/// Snapshots are not saved if that would leave less than this free on the drive.
pub const KEEP_FREE: u64 = 10 << 30;

/// Where the data folder is when the user hasn't chosen one: `%LOCALAPPDATA%\ShiftTree`.
pub fn default_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("ShiftTree")
}

/// The file in the default folder that names a chosen one.
fn pointer() -> PathBuf {
    default_dir().join("data-folder.txt")
}

/// The data folder: the one named in the pointer file, if any, else the default.
pub fn data_dir() -> PathBuf {
    chosen_dir(default_dir(), std::fs::read_to_string(pointer()).ok())
}

fn chosen_dir(default: PathBuf, pointer: Option<String>) -> PathBuf {
    match pointer.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() && Path::new(p).is_absolute() => PathBuf::from(p),
        _ => default,
    }
}

/// Uses `dir` as the data folder from now on (None: the default). Files already saved
/// stay where they are.
pub fn set_data_dir(dir: Option<&Path>) -> std::io::Result<()> {
    match dir {
        Some(d) => {
            std::fs::create_dir_all(d)?;
            std::fs::create_dir_all(default_dir())?;
            std::fs::write(pointer(), d.display().to_string())
        }
        None => match std::fs::remove_file(pointer()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

/// The Snapshot store in the data folder, which never fills its drive past [`KEEP_FREE`].
pub fn open_store() -> Result<LocalSnapshotStore, SnapshotError> {
    Ok(
        LocalSnapshotStore::open(data_dir().join("snapshots"), Retention::default())?
            .keeping_free(KEEP_FREE, |p| recycle::drive_free(p).map(|(_, f)| f)),
    )
}

/// Fingerprints are not saved if less than this is free on the drive. They take a few MB
/// at most, so they may be saved where Snapshots are not.
const FINGERPRINTS_KEEP_FREE: u64 = 1 << 30;

fn fingerprints_file() -> PathBuf {
    data_dir().join("fingerprints.bin")
}

/// The file fingerprints remembered from earlier duplicate searches.
pub fn load_fingerprints() -> dupes::Fingerprints {
    dupes::Fingerprints::load(&fingerprints_file())
}

/// Remembers them for the next run. Failing only makes that search slower.
pub fn save_fingerprints(known: &dupes::Fingerprints) {
    let dir = data_dir();
    let room = std::fs::create_dir_all(&dir).is_ok()
        && recycle::drive_free(&dir).is_some_and(|(_, free)| free >= FINGERPRINTS_KEEP_FREE);
    if room {
        let _ = known.save(&fingerprints_file());
    }
}

/// Seconds since 1970, for when a Scan finished.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_file_names_the_data_folder_only_when_it_is_a_full_path() {
        let default = PathBuf::from(r"C:\Users\me\AppData\Local\ShiftTree");
        assert_eq!(chosen_dir(default.clone(), None), default);
        assert_eq!(
            chosen_dir(default.clone(), Some("D:\\ShiftTree data\r\n".into())),
            PathBuf::from(r"D:\ShiftTree data")
        );
        assert_eq!(chosen_dir(default.clone(), Some("   ".into())), default);
        assert_eq!(
            chosen_dir(default.clone(), Some("relative\\dir".into())),
            default
        );
    }
}
