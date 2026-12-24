//! Fingerprints remembered between searches. Opening a file is what takes the time, so a
//! file whose size and modified time are the same as before is not opened again.

use std::collections::HashMap;
use std::fs::{self, File, Metadata};
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Starts the saved file; the last character is the format (and fingerprint) version.
const MAGIC: &[u8; 8] = b"STFPRNT1";
/// One saved fingerprint: path hash, size, modified time, fingerprint.
const RECORD: usize = 16 + 8 + 8 + 32;
/// More than this many (about 13 MB saved) and those of the latest search are kept.
const MAX: usize = 200_000;

#[derive(Clone, Copy)]
struct Known {
    size: u64,
    /// FILETIME, as precise as the file system keeps it.
    modified: u64,
    print: [u8; 32],
    /// Added or looked up since loading.
    used: bool,
}

/// Fingerprints by file path. Only a hash of each path is kept, not the path.
#[derive(Default)]
pub struct Fingerprints(Mutex<HashMap<[u8; 16], Known>>);

impl Fingerprints {
    fn map(&self) -> MutexGuard<'_, HashMap<[u8; 16], Known>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn len(&self) -> usize {
        self.map().len()
    }

    pub fn is_empty(&self) -> bool {
        self.map().is_empty()
    }

    /// The file's fingerprint, remembered or read now. Fails if its size isn't `size`.
    pub(crate) fn fingerprint(&self, path: &Path, size: u64) -> io::Result<[u8; 32]> {
        let same_size = |m: &Metadata| {
            if m.len() == size {
                Ok(())
            } else {
                Err(io::Error::other("changed since the scan"))
            }
        };
        let meta = fs::metadata(path)?;
        same_size(&meta)?;
        let key = key(path);
        if let Some(k) = self.map().get_mut(&key)
            && k.size == size
            && k.modified == meta.last_write_time()
        {
            k.used = true;
            return Ok(k.print);
        }
        let mut f = File::open(path)?;
        let meta = f.metadata()?;
        same_size(&meta)?;
        let print = crate::fingerprint(&mut f, size)?;
        self.map().insert(
            key,
            Known {
                size,
                modified: meta.last_write_time(),
                print,
                used: true,
            },
        );
        Ok(print)
    }

    /// Those saved at `path`; none if there is no such file or it is damaged.
    pub fn load(path: &Path) -> Self {
        Self(Mutex::new(
            fs::read(path)
                .ok()
                .and_then(|b| parse(&b))
                .unwrap_or_default(),
        ))
    }

    /// Saves them at `path`, replacing what was there only once all is written.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut out = MAGIC.to_vec();
        {
            let map = self.map();
            let all = map.len() <= MAX;
            for (key, k) in map.iter().filter(|(_, k)| all || k.used).take(MAX) {
                out.extend_from_slice(key);
                out.extend_from_slice(&k.size.to_le_bytes());
                out.extend_from_slice(&k.modified.to_le_bytes());
                out.extend_from_slice(&k.print);
            }
        }
        let check = blake3::hash(&out);
        out.extend_from_slice(check.as_bytes());
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let part = path.with_extension("part");
        fs::write(&part, &out)?;
        fs::rename(&part, path)
    }
}

fn key(path: &Path) -> [u8; 16] {
    let hash = blake3::hash(path.as_os_str().as_encoded_bytes());
    let mut key = [0; 16];
    key.copy_from_slice(&hash.as_bytes()[..16]);
    key
}

fn parse(bytes: &[u8]) -> Option<HashMap<[u8; 16], Known>> {
    let (body, check) = bytes.split_at_checked(bytes.len().checked_sub(32)?)?;
    if blake3::hash(body).as_bytes() != check {
        return None;
    }
    let records = body.strip_prefix(MAGIC)?;
    if records.len() % RECORD != 0 {
        return None;
    }
    records
        .as_chunks::<RECORD>()
        .0
        .iter()
        .map(|r| {
            Some((
                r[..16].try_into().ok()?,
                Known {
                    size: u64::from_le_bytes(r[16..24].try_into().ok()?),
                    modified: u64::from_le_bytes(r[24..32].try_into().ok()?),
                    print: r[32..].try_into().ok()?,
                    used: false,
                },
            ))
        })
        .collect()
}
