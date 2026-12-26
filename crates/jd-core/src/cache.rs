//! Snapshot cache: the last known state of each JDownloader, written
//! atomically and shown instantly on the next start while the device is
//! reached in the background.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::api::{ArchiveStatus, CaptchaJob, Package, Snapshot};

const SCHEMA: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("cache I/O: {0}")]
    Io(#[from] io::Error),
    #[error("cache encoding: {0}")]
    Encode(#[from] rmp_serde::encode::Error),
    #[error("cache decoding: {0}")]
    Decode(#[from] rmp_serde::decode::Error),
    #[error("cache schema {found} is not supported (expected {SCHEMA})")]
    Schema { found: u32 },
}

#[derive(Debug, Clone)]
pub struct LoadedSnapshot {
    pub snapshot: Snapshot,
    pub saved_at: u64,
}

/// Borrowed view used when writing, so saving does not clone whole lists.
#[derive(Serialize)]
struct CachedRef<'a> {
    schema: u32,
    saved_at: u64,
    state: &'a str,
    speed: i64,
    stop_mark: Option<i64>,
    collecting: bool,
    extracting: &'a [ArchiveStatus],
    captchas: &'a [CaptchaJob],
    downloads: &'a [Package],
    grabber: &'a [Package],
    direct: Option<&'a str>,
}

#[derive(Deserialize)]
struct CachedOwned {
    schema: u32,
    saved_at: u64,
    state: String,
    speed: i64,
    stop_mark: Option<i64>,
    collecting: bool,
    extracting: Vec<ArchiveStatus>,
    captchas: Vec<CaptchaJob>,
    downloads: Vec<Package>,
    grabber: Vec<Package>,
    direct: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SnapshotStore {
    dir: PathBuf,
}

impl SnapshotStore {
    pub fn default_location() -> PathBuf {
        dirs::cache_dir()
            .unwrap_or_else(|| std::env::temp_dir().join("myjdowngui-rust-cache"))
            .join("myjdowngui-rust")
            .join("devices")
    }

    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path_for(&self, device_id: &str) -> PathBuf {
        let safe: String = device_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        self.dir.join(format!("{safe}.snap.zst"))
    }

    pub fn load(&self, device_id: &str) -> Option<LoadedSnapshot> {
        let bytes = fs::read(self.path_for(device_id)).ok()?;
        let raw = zstd::decode_all(bytes.as_slice()).ok()?;
        let cached: CachedOwned = rmp_serde::from_slice(&raw).ok()?;
        if cached.schema != SCHEMA {
            return None;
        }
        Some(LoadedSnapshot {
            saved_at: cached.saved_at,
            snapshot: Snapshot {
                state: cached.state,
                speed: cached.speed,
                stop_mark: cached.stop_mark,
                collecting: cached.collecting,
                extracting: cached.extracting,
                captchas: cached.captchas,
                downloads: cached.downloads,
                grabber: cached.grabber,
                direct: cached.direct,
                taken: None,
            },
        })
    }

    pub fn save(&self, device_id: &str, snapshot: &Snapshot) -> Result<(), CacheError> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let body = CachedRef {
            schema: SCHEMA,
            saved_at: now,
            state: &snapshot.state,
            speed: snapshot.speed,
            stop_mark: snapshot.stop_mark,
            collecting: snapshot.collecting,
            extracting: &snapshot.extracting,
            captchas: &snapshot.captchas,
            downloads: &snapshot.downloads,
            grabber: &snapshot.grabber,
            direct: snapshot.direct.as_deref(),
        };
        let raw = rmp_serde::to_vec_named(&body)?;
        let packed = zstd::encode_all(raw.as_slice(), 3)?;
        fs::create_dir_all(&self.dir)?;
        restrict_dir(&self.dir);
        let target = self.path_for(device_id);
        let tmp = self.dir.join(format!(
            ".{}.{}.tmp",
            target.file_name().and_then(|n| n.to_str()).unwrap_or("snap"),
            std::process::id()
        ));
        write_private(&tmp, &packed)?;
        fs::rename(&tmp, &target)?;
        Ok(())
    }
}

fn restrict_dir(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = dir;
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Link, Package};
    use tempfile::tempdir;

    fn sample() -> Snapshot {
        Snapshot {
            state: "RUNNING".into(),
            speed: 1234,
            stop_mark: Some(99),
            collecting: true,
            extracting: vec![ArchiveStatus { archive_id: Some("a".into()), ..Default::default() }],
            captchas: vec![CaptchaJob { id: 7, ..Default::default() }],
            downloads: vec![Package {
                uuid: 1,
                name: "pkg".into(),
                enabled: Some(true),
                links: vec![Link { uuid: 2, name: "file.bin".into(), bytes_loaded: Some(5), ..Default::default() }],
                ..Default::default()
            }],
            grabber: vec![Package { uuid: 3, name: "grab".into(), ..Default::default() }],
            direct: Some("http://192.168.1.2:3129".into()),
            taken: None,
        }
    }

    #[test]
    fn roundtrip_and_missing_and_corrupt() {
        let dir = tempdir().unwrap();
        let store = SnapshotStore::new(dir.path().join("devices"));
        assert!(store.load("abc").is_none());
        let snap = sample();
        store.save("abc", &snap).unwrap();
        let loaded = store.load("abc").unwrap();
        assert_eq!(loaded.snapshot.state, "RUNNING");
        assert_eq!(loaded.snapshot.speed, 1234);
        assert_eq!(loaded.snapshot.downloads[0].links[0].name, "file.bin");
        assert_eq!(loaded.snapshot.grabber[0].name, "grab");
        assert_eq!(loaded.snapshot.direct.as_deref(), Some("http://192.168.1.2:3129"));
        assert!(loaded.saved_at > 0);

        // Corrupt file is ignored, not fatal.
        fs::write(store.dir().join("bad.snap.zst"), b"not a cache").unwrap();
        assert!(store.load("bad").is_none());
    }

    #[test]
    fn ids_are_sanitised_into_file_names() {
        let dir = tempdir().unwrap();
        let store = SnapshotStore::new(dir.path());
        store.save("../../etc/passwd", &sample()).unwrap();
        let names: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1);
        assert!(!names[0].to_string_lossy().contains('/'));
    }
}
