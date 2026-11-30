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
#[derive(Debug)]
pub struct FileStore {
    path: PathBuf,
    data: Mutex<BTreeMap<String, Value>>,
}

impl FileStore {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let path = path.into();
        let data = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| StoreError(format!("{}: {e}", path.display())))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(StoreError(format!("{}: {e}", path.display()))),
        };
        Ok(Self {
            path,
            data: Mutex::new(data),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn save(&self, data: &BTreeMap<String, Value>) -> Result<(), StoreError> {
        let err = |e: io::Error| StoreError(format!("{}: {e}", self.path.display()));
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(err)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(data).map_err(|e| StoreError(e.to_string()))?;
        fs::write(&tmp, bytes).map_err(err)?;
        restrict_permissions(&tmp);
        fs::rename(&tmp, &self.path).map_err(err)
    }
}

/// The store holds an API key: keep it readable by this user only, where the OS supports it.
#[cfg(unix)]
fn restrict_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) {}

impl KeyValueStore for FileStore {
    fn get(&self, key: &str) -> Option<Value> {
        self.data.lock().expect("store lock").get(key).cloned()
    }
    fn set(&self, key: &str, value: Value) -> Result<(), StoreError> {
        let mut data = self.data.lock().expect("store lock");
        data.insert(key.to_owned(), value);
        self.save(&data)
    }
    fn remove(&self, key: &str) -> Result<(), StoreError> {
        let mut data = self.data.lock().expect("store lock");
        if data.remove(key).is_some() {
            self.save(&data)?;
        }
        Ok(())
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
