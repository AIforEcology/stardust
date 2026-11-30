//! Client settings: Core address, which app surfaces the user switched on, and the local
//! pseudonymous ID (spec §14.1). Mirrors the extension's `src/settings.ts`.

use serde::{Deserialize, Serialize};

use crate::adapters::Surface;
use crate::store::{get_as, set_as, KeyValueStore, StoreError};

/// Set at build time (`STARDUST_API_BASE`, as for the extension): the hosted Core for release
/// builds, a local Core otherwise.
pub const DEFAULT_API_BASE: &str = match option_env!("STARDUST_API_BASE") {
    Some(base) => base,
    None => "http://localhost:8080",
};

const SETTINGS_KEY: &str = "settings";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub api_base: String,
    /// Surfaces the user opted in to, as `"<app id>:<surface>"` (spec §14.1: explicit opt-in).
    #[serde(default)]
    pub enabled: Vec<String>,
    /// Random UUID, used with a Core that doesn't issue keys.
    pub user_id: String,
}

fn surface_key(app_id: &str, surface: Surface) -> String {
    format!("{app_id}:{}", surface.as_str())
}

impl Settings {
    pub fn is_enabled(&self, app_id: &str, surface: Surface) -> bool {
        self.enabled
            .iter()
            .any(|k| *k == surface_key(app_id, surface))
    }
}

/// Current settings, creating the local user ID on first use.
pub fn load(store: &dyn KeyValueStore) -> Result<Settings, StoreError> {
    if let Some(s) = get_as::<Settings>(store, SETTINGS_KEY) {
        return Ok(s);
    }
    let s = Settings {
        api_base: DEFAULT_API_BASE.to_owned(),
        enabled: Vec::new(),
        user_id: uuid::Uuid::new_v4().to_string(),
    };
    set_as(store, SETTINGS_KEY, &s)?;
    Ok(s)
}

fn save(store: &dyn KeyValueStore, s: &Settings) -> Result<(), StoreError> {
    set_as(store, SETTINGS_KEY, s)
}

pub fn set_enabled(
    store: &dyn KeyValueStore,
    app_id: &str,
    surface: Surface,
    on: bool,
) -> Result<(), StoreError> {
    let mut s = load(store)?;
    let key = surface_key(app_id, surface);
    s.enabled.retain(|k| *k != key);
    if on {
        s.enabled.push(key);
    }
    save(store, &s)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiBaseError {
    /// Not an `http://` or `https://` address.
    Invalid,
    /// Plain `http` is allowed only for this computer (localhost).
    InsecureRemote,
}

impl std::fmt::Display for ApiBaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ApiBaseError::Invalid => "Enter a Core address starting with https://",
            ApiBaseError::InsecureRemote => "Use https:// for a Core on another computer (http:// is allowed only for localhost)",
        })
    }
}

impl std::error::Error for ApiBaseError {}

/// The origin of a Core address (`scheme://host[:port]`, lowercase, no path), or why it can't be used.
/// Like the extension, only localhost may use plain `http`.
pub fn normalize_api_base(input: &str) -> Result<String, ApiBaseError> {
    let input = input.trim();
    let input = if input.is_empty() {
        DEFAULT_API_BASE
    } else {
        input
    };
    let (scheme, rest) = input.split_once("://").ok_or(ApiBaseError::Invalid)?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(ApiBaseError::Invalid);
    }
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if authority.is_empty() || authority.contains('@') || authority.contains(char::is_whitespace) {
        return Err(ApiBaseError::Invalid);
    }
    let host = if authority.starts_with('[') {
        authority
            .split(']')
            .next()
            .map(|h| format!("{h}]"))
            .unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or("").to_owned()
    };
    let local = matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]");
    if scheme == "http" && !local {
        return Err(ApiBaseError::InsecureRemote);
    }
    Ok(format!("{scheme}://{authority}"))
}

pub fn set_api_base(
    store: &dyn KeyValueStore,
    input: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let base = normalize_api_base(input)?;
    let mut s = load(store)?;
    s.api_base = base.clone();
    save(store, &s)?;
    Ok(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MemoryStore;

    #[test]
    fn core_addresses_are_checked() {
        assert_eq!(
            normalize_api_base("https://Core.AIforE.org/v1/").unwrap(),
            "https://core.aifore.org"
        );
        assert_eq!(
            normalize_api_base("http://localhost:8080/").unwrap(),
            "http://localhost:8080"
        );
        assert_eq!(
            normalize_api_base("http://127.0.0.1:9000").unwrap(),
            "http://127.0.0.1:9000"
        );
        assert_eq!(
            normalize_api_base("http://example.org"),
            Err(ApiBaseError::InsecureRemote)
        );
        assert_eq!(
            normalize_api_base("ftp://example.org"),
            Err(ApiBaseError::Invalid)
        );
        assert_eq!(
            normalize_api_base("https://user@example.org"),
            Err(ApiBaseError::Invalid)
        );
        assert_eq!(
            normalize_api_base("core.aifore.org"),
            Err(ApiBaseError::Invalid)
        );
    }

    #[test]
    fn opt_in_is_per_app_and_surface() {
        let store = MemoryStore::default();
        let s = load(&store).unwrap();
        assert!(s.enabled.is_empty(), "off by default");
        set_enabled(&store, "claude", Surface::Macos, true).unwrap();
        let s = load(&store).unwrap();
        assert!(s.is_enabled("claude", Surface::Macos));
        assert!(!s.is_enabled("claude", Surface::Windows));
        set_enabled(&store, "claude", Surface::Macos, false).unwrap();
        assert!(!load(&store).unwrap().is_enabled("claude", Surface::Macos));
        // The local ID is created once and kept.
        assert_eq!(load(&store).unwrap().user_id, s.user_id);
    }
}
