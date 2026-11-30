//! AI-company adapters (docs/architecture/native-clients.md §5).
//!
//! The data lives in `subscriber-client/adapters/apps.json`, shared by every client and bundled
//! at build time (no remote configuration). The model-label parsers it names are here, as
//! reviewed code with test vectors in `subscriber-client/conformance/model-labels.json`; they
//! match the extension's parsers in `src/sites.ts`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use regex_lite::Regex;
use serde::Deserialize;

const APPS_JSON: &str = include_str!("../../../../adapters/apps.json");

/// Where an AI product appears. `Web` is the browser; the rest are native apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Surface {
    Web,
    Macos,
    Windows,
    Linux,
    Android,
    Ios,
    /// The product's developer API, measured through the gateway or an SDK.
    Api,
}

impl Surface {
    pub fn as_str(self) -> &'static str {
        match self {
            Surface::Web => "web",
            Surface::Macos => "macos",
            Surface::Windows => "windows",
            Surface::Linux => "linux",
            Surface::Android => "android",
            Surface::Ios => "ios",
            Surface::Api => "api",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "web" => Surface::Web,
            "macos" => Surface::Macos,
            "windows" => Surface::Windows,
            "linux" => Surface::Linux,
            "android" => Surface::Android,
            "ios" => Surface::Ios,
            "api" => Surface::Api,
            _ => return None,
        })
    }
}

impl serde::Serialize for Surface {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Surface {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Surface::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown surface {s:?}")))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SurfaceInfo {
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default)]
    pub bundle_id: Option<String>,
    #[serde(default)]
    pub process: Option<String>,
    #[serde(default)]
    pub package: Option<String>,
    /// Date the surface was last checked on the live app; `None` means never.
    #[serde(default)]
    pub verified: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiInfo {
    pub format: String,
    #[serde(default)]
    pub hosts: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AppAdapter {
    pub id: String,
    pub name: String,
    pub company: String,
    /// Provider slug Core prices the product under (`gen_ai.provider.name`).
    pub provider: String,
    #[serde(default)]
    pub model_parser: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub surfaces: BTreeMap<String, SurfaceInfo>,
    #[serde(default)]
    pub api: Option<ApiInfo>,
}

impl AppAdapter {
    pub fn surface(&self, surface: Surface) -> Option<&SurfaceInfo> {
        self.surfaces.get(surface.as_str())
    }

    /// Whether native capture may run on this surface: it must be listed and verified on the live app.
    /// The API surface is always allowed when the adapter declares an API format.
    pub fn capture_verified(&self, surface: Surface) -> bool {
        match surface {
            Surface::Api => self.api.is_some(),
            _ => self.surface(surface).is_some_and(|s| s.verified.is_some()),
        }
    }

    /// Turn a model label shown in the app into an API model ID, with this adapter's parser.
    pub fn parse_model(&self, label: &str) -> Option<String> {
        parse_model(self.model_parser.as_deref()?, label)
    }
}

#[derive(Debug, Deserialize)]
struct AdapterFile {
    version: u32,
    apps: Vec<AppAdapter>,
}

static APPS: OnceLock<Vec<AppAdapter>> = OnceLock::new();

/// Every bundled adapter.
pub fn apps() -> &'static [AppAdapter] {
    APPS.get_or_init(|| {
        let file: AdapterFile =
            serde_json::from_str(APPS_JSON).expect("adapters/apps.json is valid");
        assert_eq!(file.version, 1, "unsupported adapters/apps.json version");
        file.apps
    })
}

pub fn app_by_id(id: &str) -> Option<&'static AppAdapter> {
    apps().iter().find(|a| a.id == id)
}

pub fn app_for_host(host: &str) -> Option<&'static AppAdapter> {
    let host = host.to_ascii_lowercase();
    apps().iter().find(|a| {
        a.surface(Surface::Web)
            .is_some_and(|s| s.hosts.contains(&host))
    })
}

/// The adapter whose native app on `surface` has this identifier (bundle ID, process name or package).
pub fn app_for_native_id(surface: Surface, native_id: &str) -> Option<&'static AppAdapter> {
    apps().iter().find(|a| {
        a.surface(surface).is_some_and(|s| {
            [&s.bundle_id, &s.process, &s.package]
                .into_iter()
                .flatten()
                .any(|id| id.eq_ignore_ascii_case(native_id))
        })
    })
}

/// Apply a named parser. Unknown parser names return `None`.
pub fn parse_model(parser: &str, label: &str) -> Option<String> {
    match parser {
        "claude_label" => parse_claude_label(label),
        "chatgpt_slug" => parse_chatgpt_slug(label),
        "gemini_mode" => parse_gemini_mode(label),
        _ => None,
    }
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid pattern"))
}

/// `"Model: Opus 5.5 Medium"` → `claude-opus-5-5`. The trailing effort level is ignored.
pub fn parse_claude_label(label: &str) -> Option<String> {
    static PREFIX: OnceLock<Regex> = OnceLock::new();
    static NAME: OnceLock<Regex> = OnceLock::new();
    let rest = re(&PREFIX, r"(?i)^\s*model:\s*").replace(label, "");
    let caps = re(
        &NAME,
        r"(?i)\b(opus|sonnet|haiku|fable)\s+(\d+(?:\.\d+)?)\b",
    )
    .captures(&rest)?;
    Some(format!(
        "claude-{}-{}",
        caps[1].to_lowercase(),
        caps[2].replacen('.', "-", 1)
    ))
}

/// ChatGPT's `data-message-model-slug` uses hyphens where API IDs use dots: `gpt-5-6` → `gpt-5.6`.
pub fn parse_chatgpt_slug(slug: &str) -> Option<String> {
    static SLUG: OnceLock<Regex> = OnceLock::new();
    let s = slug.trim().to_lowercase();
    if s.is_empty() {
        return None;
    }
    let out = match re(&SLUG, r"^gpt-(\d+)-(\d+)($|-.*$)").captures(&s) {
        Some(c) => format!("gpt-{}.{}{}", &c[1], &c[2], &c[3]),
        None => s,
    };
    Some(out)
}

/// Gemini shows a mode (`"Open mode picker, currently Flash"`), not a version: → `gemini-flash`,
/// which sets the size tier. With no exact version there's no price, so cost stays unknown.
pub fn parse_gemini_mode(label: &str) -> Option<String> {
    static MODE: OnceLock<Regex> = OnceLock::new();
    static SPACE: OnceLock<Regex> = OnceLock::new();
    let caps = re(&MODE, r"(?i)currently\s+(.+?)\s*$").captures(label)?;
    let mode = caps[1].trim().to_lowercase();
    Some(format!(
        "gemini-{}",
        re(&SPACE, r"\s+").replace_all(&mode, "-")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_adapters_load() {
        assert!(app_by_id("claude").is_some());
        assert_eq!(
            app_for_host("CLAUDE.AI").map(|a| a.id.as_str()),
            Some("claude")
        );
        assert_eq!(
            app_for_host("chat.openai.com").map(|a| a.provider.as_str()),
            Some("openai")
        );
        assert_eq!(
            app_for_native_id(Surface::Android, "com.openai.chatgpt").map(|a| a.id.as_str()),
            Some("chatgpt")
        );
        // Web surfaces the extension verified; native ones not yet.
        let claude = app_by_id("claude").unwrap();
        assert!(claude.capture_verified(Surface::Web));
        assert!(!claude.capture_verified(Surface::Macos));
        assert!(claude.capture_verified(Surface::Api));
    }

    #[test]
    fn web_hosts_match_the_extension() {
        // Keep in step with SITES in subscriber-client/browser-extension/src/sites.ts.
        let hosts = |id: &str| {
            app_by_id(id)
                .unwrap()
                .surface(Surface::Web)
                .unwrap()
                .hosts
                .clone()
        };
        assert_eq!(hosts("claude"), ["claude.ai"]);
        assert_eq!(hosts("chatgpt"), ["chatgpt.com", "chat.openai.com"]);
        assert_eq!(hosts("gemini"), ["gemini.google.com"]);
    }
}
