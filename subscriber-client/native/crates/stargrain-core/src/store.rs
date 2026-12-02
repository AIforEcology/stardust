//! The `KeyValueStore` port: where a client keeps settings, keys, running totals and the outbox.
//! Desktop and the CLI use [`FileStore`]; Android and iOS shells implement the trait over their
//! own storage (DataStore, app-group `UserDefaults`).

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

#[derive(Debug)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "storage error: {}", self.0)
    }
}

impl std::error::Error for StoreError {}

pub trait KeyValueStore {
    fn get(&self, key: &str) -> Option<Value>;
    fn set(&self, key: &str, value: Value) -> Result<(), StoreError>;
    fn remove(&self, key: &str) -> Result<(), StoreError>;
}

/// In memory only: tests, and shells that persist elsewhere.
#[derive(Debug, Default)]
pub struct MemoryStore(Mutex<BTreeMap<String, Value>>);

impl KeyValueStore for MemoryStore {
    fn get(&self, key: &str) -> Option<Value> {
        self.0.lock().expect("store lock").get(key).cloned()
    }
    fn set(&self, key: &str, value: Value) -> Result<(), StoreError> {
        self.0
            .lock()
            .expect("store lock")
            .insert(key.to_owned(), value);
        Ok(())
    }
    fn remove(&self, key: &str) -> Result<(), StoreError> {
        self.0.lock().expect("store lock").remove(key);
        Ok(())
    }
}

/// One JSON file, rewritten atomically (write to a temporary file, then rename) on every change.
/// Safe for several processes on one file: reads pick up other processes' writes, and each write
/// re-reads the file under a lock file and changes only its own key.
#[derive(Debug)]
pub struct FileStore {
    path: PathBuf,
    inner: Mutex<Inner>,
}

#[derive(Debug)]
struct Inner {
    data: BTreeMap<String, Value>,
    /// The file as last read or written by this process, to notice writes by another.
    seen: Option<Stamp>,
}

/// What identifies a version of the file: modification time and length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp(std::time::SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok()?;
    Some(Stamp(m.modified().ok()?, m.len()))
}

/// A lock file next to the state file, held while one process reads, changes and saves it, so two
/// processes on one file (the desktop app and the CLI; an iOS app and its share extension) never
/// overwrite each other's changes. A lock older than [`STALE_LOCK`] is from a crashed process.
struct FileLock(PathBuf);

const STALE_LOCK: std::time::Duration = std::time::Duration::from_secs(10);

impl FileLock {
    fn acquire(state: &Path) -> Result<Self, StoreError> {
        let path = state.with_extension("json.lock");
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > STALE_LOCK);
                    if stale {
                        let _ = fs::remove_file(&path);
                    } else if std::time::Instant::now() > deadline {
                        return Err(StoreError(format!("{} is locked", state.display())));
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
                Err(e) => return Err(StoreError(format!("{}: {e}", path.display()))),
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn read_file(path: &Path) -> Result<BTreeMap<String, Value>, StoreError> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| StoreError(format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(StoreError(format!("{}: {e}", path.display()))),
    }
}

impl FileStore {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let path = path.into();
        let seen = stamp(&path);
        let data = read_file(&path)?;
        Ok(Self {
            path,
            inner: Mutex::new(Inner { data, seen }),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Re-read the file if another process changed it since this one last read or wrote it.
    fn refresh(&self, inner: &mut Inner) {
        let now = stamp(&self.path);
        if now != inner.seen {
            if let Ok(data) = read_file(&self.path) {
                inner.data = data;
                inner.seen = now;
            }
        }
    }

    fn save(&self, inner: &mut Inner) -> Result<(), StoreError> {
        let err = |e: io::Error| StoreError(format!("{}: {e}", self.path.display()));
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(err)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let bytes =
            serde_json::to_vec_pretty(&inner.data).map_err(|e| StoreError(e.to_string()))?;
        fs::write(&tmp, bytes).map_err(err)?;
        restrict_permissions(&tmp);
        fs::rename(&tmp, &self.path).map_err(err)?;
        inner.seen = stamp(&self.path);
        Ok(())
    }

    /// Lock, re-read, change, save: the change lands on the file's latest content.
    fn update(
        &self,
        change: impl FnOnce(&mut BTreeMap<String, Value>) -> bool,
    ) -> Result<(), StoreError> {
        let mut inner = self.inner.lock().expect("store lock");
        let _lock = FileLock::acquire(&self.path)?;
        inner.data = read_file(&self.path)?;
        if change(&mut inner.data) {
            self.save(&mut inner)
        } else {
            inner.seen = stamp(&self.path);
            Ok(())
        }
    }
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) {}

impl KeyValueStore for FileStore {
    fn get(&self, key: &str) -> Option<Value> {
        let mut inner = self.inner.lock().expect("store lock");
        self.refresh(&mut inner);
        inner.data.get(key).cloned()
    }
    fn set(&self, key: &str, value: Value) -> Result<(), StoreError> {
        self.update(|data| {
            data.insert(key.to_owned(), value);
            true
        })
    }
    fn remove(&self, key: &str) -> Result<(), StoreError> {
        self.update(|data| data.remove(key).is_some())
    }
}

/// Read a typed value, treating a missing or unreadable entry as absent.
pub fn get_as<T: serde::de::DeserializeOwned>(store: &dyn KeyValueStore, key: &str) -> Option<T> {
    store.get(key).and_then(|v| serde_json::from_value(v).ok())
}

pub fn set_as<T: serde::Serialize>(
    store: &dyn KeyValueStore,
    key: &str,
    value: &T,
) -> Result<(), StoreError> {
    store.set(
        key,
        serde_json::to_value(value).map_err(|e| StoreError(e.to_string()))?,
    )
}
