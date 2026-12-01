//! Stargrain local gateway (native-clients.md §4.2, §4.3).
//!
//! A small HTTP server on loopback with two jobs:
//!
//! - **API proxy.** `/<route>/<path>` is forwarded unchanged to the AI company's API
//!   (`/anthropic/v1/messages` → `https://api.anthropic.com/v1/messages`), and the response is
//!   streamed back unchanged while the token usage in it is read. Apps opt in by setting their
//!   API address, for example `ANTHROPIC_BASE_URL=http://127.0.0.1:4319/anthropic`.
//! - **OTLP receiver.** `POST /v1/logs` (OTLP/HTTP, JSON or protobuf, optionally gzip) turns the
//!   per-response log events of Claude Code, Codex CLI and Gemini CLI into measured usage.
//!
//! Rules: loopback only; never a man-in-the-middle (no certificates, only apps pointed here);
//! API keys and bodies are passed through, never stored or logged; requests from web pages
//! (an `Origin` header) and with a foreign `Host` are refused, so a website can't use it.

pub mod connect;
pub mod otlp;
pub mod protobuf;
pub mod proxy;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use stargrain_core::extract::{Provider, Usage};

/// Default port: next to OTLP/HTTP's 4318, so it doesn't collide with a local collector.
pub const DEFAULT_PORT: u16 = 4319;

/// An upstream API the proxy forwards to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// Path prefix without slashes, e.g. `anthropic`.
    pub prefix: String,
    pub provider: Provider,
    /// Base URL without a trailing slash, e.g. `https://api.anthropic.com`.
    pub upstream: String,
}

/// The built-in routes. `STARGRAIN_UPSTREAM_<PREFIX>` overrides an upstream (tests, self-hosted
/// compatible servers).
pub fn default_routes() -> Vec<Route> {
    let route = |prefix: &str, provider, upstream: &str| {
        let var = format!("STARGRAIN_UPSTREAM_{}", prefix.to_ascii_uppercase());
        let upstream = std::env::var(var).unwrap_or_else(|_| upstream.to_owned());
        Route {
            prefix: prefix.into(),
            provider,
            upstream: upstream.trim_end_matches('/').to_owned(),
        }
    };
    vec![
        route(
            "anthropic",
            Provider::Anthropic,
            "https://api.anthropic.com",
        ),
        route("openai", Provider::Openai, "https://api.openai.com"),
        route(
            "gemini",
            Provider::Google,
            "https://generativelanguage.googleapis.com",
        ),
        route("ollama", Provider::Ollama, "http://127.0.0.1:11434"),
    ]
}

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub routes: Vec<Route>,
    /// Bearer token the OTLP receiver requires (`None`: no token, for tests only).
    pub otlp_token: Option<String>,
}

/// Counters for the health check and the panel.
#[derive(Debug, Default)]
pub struct Stats {
    /// Responses whose usage was measured and handed to the recorder.
    pub measured: AtomicU64,
    /// Successful responses that carried no usage (e.g. an OpenAI chat stream without `include_usage`).
    pub unmetered: AtomicU64,
    /// Usage records from the OTLP receiver.
    pub otlp_records: AtomicU64,
    /// Requests refused (foreign host, web origin, bad token).
    pub refused: AtomicU64,
}

pub struct Gateway {
    server: Arc<tiny_http::Server>,
    pub stats: Arc<Stats>,
    pub port: u16,
}

impl Gateway {
    /// Bind to `127.0.0.1:<port>` (port 0 picks a free one). Measured usage is sent to `usage_tx`.
    pub fn bind(
        config: Config,
        usage_tx: Sender<Usage>,
    ) -> Result<(Self, impl FnOnce() + Send), String> {
        let server =
            tiny_http::Server::http(("127.0.0.1", config.port)).map_err(|e| e.to_string())?;
        let port = server
            .server_addr()
            .to_ip()
            .map(|a| a.port())
            .ok_or("not an IP listener")?;
        let server = Arc::new(server);
        let stats = Arc::new(Stats::default());
        let ctx = Arc::new(proxy::Context {
            port,
            routes: config.routes,
            otlp_token: config.otlp_token,
            usage_tx,
            stats: stats.clone(),
            agent: proxy::upstream_agent(),
        });
        let srv = server.clone();
        let serve = move || {
            for request in srv.incoming_requests() {
                let ctx = ctx.clone();
                std::thread::spawn(move || proxy::handle(&ctx, request));
            }
        };
        Ok((
            Self {
                server,
                stats,
                port,
            },
            serve,
        ))
    }

    /// Stop accepting requests; the serve loop returns.
    pub fn shutdown(&self) {
        self.server.unblock();
    }

    pub fn health(&self) -> serde_json::Value {
        json!({
            "ok": true,
            "measured": self.stats.measured.load(Ordering::Relaxed),
            "unmetered": self.stats.unmetered.load(Ordering::Relaxed),
            "otlp_records": self.stats.otlp_records.load(Ordering::Relaxed),
            "refused": self.stats.refused.load(Ordering::Relaxed),
        })
    }
}

/// Receive usage until every sender is gone, handing each to `record`. Calls `idle` about once a
/// minute when nothing arrives (the shell flushes its outbox there).
pub fn run_recorder(rx: Receiver<Usage>, mut record: impl FnMut(Usage), mut idle: impl FnMut()) {
    loop {
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(u) => record(u),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => idle(),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// A random token for the OTLP receiver.
pub fn new_token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// How to point one app or tool at the gateway: shown by the CLI and the desktop panel.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Setup {
    pub name: &'static str,
    /// Where the settings go.
    pub place: &'static str,
    pub settings: String,
    pub note: Option<&'static str>,
}

/// Settings for each supported app and tool, for a gateway at `base` (`http://127.0.0.1:4319`).
pub fn setup(base: &str, token: &str) -> Vec<Setup> {
    let twice = Some(
        "Use this or the API address above for this tool, not both, or its usage is counted twice.",
    );
    vec![
        Setup { name: "Anthropic API", place: "the app's environment", settings: format!("ANTHROPIC_BASE_URL={base}/anthropic"), note: None },
        Setup {
            name: "OpenAI API",
            place: "the app's environment",
            settings: format!("OPENAI_BASE_URL={base}/openai/v1"),
            note: Some("Streamed chat completions are measured only when the app sets stream_options.include_usage."),
        },
        Setup { name: "Gemini API", place: "the client's base URL", settings: format!("{base}/gemini"), note: None },
        Setup { name: "Ollama", place: "the client's base URL", settings: format!("{base}/ollama"), note: None },
        Setup {
            name: "Claude Code",
            place: "the environment, or \"env\" in ~/.claude/settings.json",
            settings: [
                "CLAUDE_CODE_ENABLE_TELEMETRY=1".to_owned(),
                "OTEL_LOGS_EXPORTER=otlp".to_owned(),
                format!("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT={base}/v1/logs"),
                format!("OTEL_EXPORTER_OTLP_LOGS_HEADERS=Authorization=Bearer {token}"),
            ]
            .join("\n"),
            note: twice,
        },
        Setup {
            name: "Codex CLI",
            place: "~/.codex/config.toml",
            settings: format!(
                "[otel]\nexporter = {{ otlp-http = {{ endpoint = \"{base}/v1/logs\", protocol = \"binary\", headers = {{ \"Authorization\" = \"Bearer {token}\" }} }} }}"
            ),
            note: twice,
        },
        Setup {
            name: "Gemini CLI",
            place: "the environment",
            settings: [
                "GEMINI_TELEMETRY_ENABLED=true".to_owned(),
                "GEMINI_TELEMETRY_TARGET=local".to_owned(),
                "GEMINI_TELEMETRY_OTLP_PROTOCOL=http".to_owned(),
                format!("GEMINI_TELEMETRY_OTLP_ENDPOINT={base}"),
                format!("GEMINI_TELEMETRY_OTLP_HEADERS=Authorization=Bearer {token}"),
            ]
            .join("\n"),
            note: twice,
        },
    ]
}
