//! Connecting AI coding tools to the gateway without any setup by the user (native-clients.md §4.4).
//!
//! Claude Code, Codex CLI and Gemini CLI each read their telemetry settings from a file in the
//! user's home folder. [`connect`] writes the gateway's OTLP address and token there, [`disconnect`]
//! removes exactly what it wrote, and [`status`] reports where each tool stands. Only telemetry is
//! set this way: when Stargrain isn't running the tools just drop their reports. API addresses
//! (`ANTHROPIC_BASE_URL` and the like) are never set automatically, since an app pointed at a
//! gateway that isn't running stops working.
//!
//! Rules:
//! - A tool that already sends telemetry somewhere else is left alone ([`State::OtherTelemetry`]).
//! - A file that can't be read or parsed is never rewritten.
//! - Writes go to a temporary file first and are renamed into place, so a crash can't leave a
//!   half-written config behind.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Map, Value};

/// A coding tool Stargrain can connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tool {
    ClaudeCode,
    Codex,
    GeminiCli,
}

impl Tool {
    pub const ALL: [Tool; 3] = [Tool::ClaudeCode, Tool::Codex, Tool::GeminiCli];

    pub fn id(self) -> &'static str {
        match self {
            Tool::ClaudeCode => "claude-code",
            Tool::Codex => "codex",
            Tool::GeminiCli => "gemini-cli",
        }
    }

    pub fn from_id(id: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::ClaudeCode => "Claude Code",
            Tool::Codex => "Codex CLI",
            Tool::GeminiCli => "Gemini CLI",
        }
    }

    /// The tool's own folder; it's installed (or has been run) when this exists.
    fn dir(self, home: &Path) -> PathBuf {
        home.join(match self {
            Tool::ClaudeCode => ".claude",
            Tool::Codex => ".codex",
            Tool::GeminiCli => ".gemini",
        })
    }

    /// The settings file Stargrain writes to.
    pub fn config_path(self, home: &Path) -> PathBuf {
        self.dir(home).join(match self {
            Tool::Codex => "config.toml",
            _ => "settings.json",
        })
    }
}

/// Where a tool stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "detail", rename_all = "kebab-case")]
pub enum State {
    /// Not found on this computer.
    NotInstalled,
    /// Sending its telemetry to this gateway.
    Connected,
    /// Installed, not connected.
    NotConnected,
    /// Already sends telemetry somewhere else; left alone.
    OtherTelemetry,
    /// Its settings file couldn't be read or parsed; left alone.
    Unreadable(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolStatus {
    pub id: &'static str,
    pub name: &'static str,
    #[serde(flatten)]
    pub state: State,
    pub config_path: PathBuf,
}

/// The user's home folder: `HOME`, or `USERPROFILE` on Windows.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// The gateway address tools are pointed at, e.g. `http://127.0.0.1:4319`.
fn is_ours(url: &str, base: &str) -> bool {
    url.trim_end_matches('/')
        .starts_with(base.trim_end_matches('/'))
}

pub fn status(tool: Tool, home: &Path, base: &str) -> ToolStatus {
    let state = match tool {
        _ if !tool.dir(home).is_dir() => State::NotInstalled,
        Tool::ClaudeCode => claude::state(&tool.config_path(home), base),
        Tool::Codex => codex::state(&tool.config_path(home), base),
        Tool::GeminiCli => gemini::state(&tool.config_path(home), base),
    };
    ToolStatus {
        id: tool.id(),
        name: tool.name(),
        state,
        config_path: tool.config_path(home),
    }
}

/// Point the tool's telemetry at the gateway (or refresh the address and token). Does nothing to
/// a tool that isn't installed, sends telemetry elsewhere, or has an unreadable settings file.
pub fn connect(tool: Tool, home: &Path, base: &str, token: &str) -> io::Result<ToolStatus> {
    let before = status(tool, home, base);
    if matches!(before.state, State::Connected | State::NotConnected) {
        let path = tool.config_path(home);
        match tool {
            Tool::ClaudeCode => claude::connect(&path, base, token)?,
            Tool::Codex => codex::connect(&path, base, token)?,
            Tool::GeminiCli => gemini::connect(&path, base, token)?,
        }
    }
    Ok(status(tool, home, base))
}

/// Remove what [`connect`] wrote. Settings the user made themselves are kept.
pub fn disconnect(tool: Tool, home: &Path, base: &str) -> io::Result<ToolStatus> {
    let path = tool.config_path(home);
    if status(tool, home, base).state == State::Connected {
        match tool {
            Tool::ClaudeCode => claude::disconnect(&path)?,
            Tool::Codex => codex::disconnect(&path)?,
            Tool::GeminiCli => gemini::disconnect(&path, base)?,
        }
    }
    Ok(status(tool, home, base))
}

/// Write via a temporary file in the same folder, then rename over the target.
fn write_atomic(path: &Path, contents: &str) -> io::Result<()> {
    // Unchanged: don't touch the file (the app re-checks tools every few minutes, and tools such
    // as Claude Code watch their settings file).
    if fs::read_to_string(path).is_ok_and(|old| old == contents) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("stargrain-tmp");
    fs::write(&tmp, contents)?;
    // Keep the original's permissions (these files can hold the user's own secrets).
    if let Ok(meta) = fs::metadata(path) {
        let _ = fs::set_permissions(&tmp, meta.permissions());
    }
    fs::rename(&tmp, path)
}

/// A JSON settings file: missing = empty object; unparsable or not an object = error.
fn read_json(path: &Path) -> Result<Map<String, Value>, String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e.to_string()),
        Ok(s) if s.trim().is_empty() => Ok(Map::new()),
        Ok(s) => match serde_json::from_str::<Value>(&s) {
            Ok(Value::Object(m)) => Ok(m),
            Ok(_) => Err("not a JSON object".into()),
            Err(e) => Err(e.to_string()),
        },
    }
}

fn write_json(path: &Path, map: Map<String, Value>) -> io::Result<()> {
    let mut s = serde_json::to_string_pretty(&Value::Object(map)).map_err(io::Error::other)?;
    s.push('\n');
    write_atomic(path, &s)
}

/// Claude Code: the `env` block of `~/.claude/settings.json`.
mod claude {
    use super::*;

    /// Lists the `env` keys Stargrain added, so disconnecting removes only those.
    const ADDED: &str = "STARGRAIN_ADDED";

    fn wanted(base: &str, token: &str) -> [(&'static str, String); 4] {
        let base = base.trim_end_matches('/');
        [
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "1".into()),
            ("OTEL_LOGS_EXPORTER", "otlp".into()),
            (
                "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT",
                format!("{base}/v1/logs"),
            ),
            (
                "OTEL_EXPORTER_OTLP_LOGS_HEADERS",
                format!("Authorization=Bearer {token}"),
            ),
        ]
    }

    fn env_str<'a>(env: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
        env.get(k).and_then(Value::as_str)
    }

    pub fn state(path: &Path, base: &str) -> State {
        let settings = match read_json(path) {
            Ok(m) => m,
            Err(e) => return State::Unreadable(e),
        };
        let empty = Map::new();
        let env = settings
            .get("env")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let endpoint = env_str(env, "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT")
            .or_else(|| env_str(env, "OTEL_EXPORTER_OTLP_ENDPOINT"));
        let exporter = env_str(env, "OTEL_LOGS_EXPORTER");
        match (endpoint, exporter) {
            (Some(e), _) if is_ours(e, base) => {
                if env_str(env, "OTEL_EXPORTER_OTLP_LOGS_HEADERS").is_some()
                    && env.contains_key(ADDED)
                {
                    State::Connected
                } else {
                    // Pointed here by hand, without the token: connecting fixes it.
                    State::NotConnected
                }
            }
            (Some(_), _) => State::OtherTelemetry,
            (None, Some(x)) if x != "otlp" => State::OtherTelemetry,
            _ => State::NotConnected,
        }
    }

    pub fn connect(path: &Path, base: &str, token: &str) -> io::Result<()> {
        let mut settings = read_json(path).map_err(io::Error::other)?;
        let env = settings
            .entry("env")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| io::Error::other("\"env\" is not an object"))?;
        let mut added: Vec<String> = env_str(env, ADDED)
            .map(|s| s.split(',').map(str::to_owned).collect())
            .unwrap_or_default();
        // A hand-made pointer at this gateway without a token (the panel's old copy-paste
        // instructions): replaced by the per-signal settings below.
        if env_str(env, "OTEL_EXPORTER_OTLP_ENDPOINT").is_some_and(|e| is_ours(e, base)) {
            env.remove("OTEL_EXPORTER_OTLP_ENDPOINT");
            env.remove("OTEL_EXPORTER_OTLP_PROTOCOL");
        }
        for (k, v) in wanted(base, token) {
            if !env.contains_key(k) && !added.iter().any(|a| a == k) {
                added.push(k.to_owned());
            }
            env.insert(k.to_owned(), json!(v));
        }
        env.insert(ADDED.to_owned(), json!(added.join(",")));
        write_json(path, settings)
    }

    pub fn disconnect(path: &Path) -> io::Result<()> {
        let mut settings = read_json(path).map_err(io::Error::other)?;
        if let Some(env) = settings.get_mut("env").and_then(Value::as_object_mut) {
            let added: Vec<String> = env_str(env, ADDED)
                .map(|s| s.split(',').map(str::to_owned).collect())
                .unwrap_or_default();
            for k in added.iter().chain([&ADDED.to_owned()]) {
                env.remove(k.as_str());
            }
            if env.is_empty() {
                settings.remove("env");
            }
        }
        write_json(path, settings)
    }
}

/// Codex CLI: an `[otel]` table in `~/.codex/config.toml`, between marker comments.
mod codex {
    use super::*;

    const BEGIN: &str = "# >>> Stargrain: measures token use; turn off in the Stargrain panel >>>";
    const END: &str = "# <<< Stargrain <<<";

    /// The file with Stargrain's block removed, and whether there was one.
    fn without_block(text: &str) -> (String, bool) {
        let mut out = String::new();
        let mut inside = false;
        let mut found = false;
        for line in text.split_inclusive('\n') {
            let t = line.trim();
            if t == BEGIN {
                inside = true;
                found = true;
            } else if inside && t == END {
                inside = false;
            } else if !inside {
                out.push_str(line);
            }
        }
        (out, found)
    }

    /// Whether the user's own config (outside Stargrain's block) configures OpenTelemetry.
    fn has_own_otel(text: &str) -> bool {
        text.lines().any(|l| {
            let t = l.trim_start();
            t.starts_with("[otel]")
                || t.starts_with("[otel.")
                || t.starts_with("otel.")
                || t.starts_with("otel =")
                || t.starts_with("otel=")
        })
    }

    fn read(path: &Path) -> Result<String, String> {
        match fs::read_to_string(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            r => r.map_err(|e| e.to_string()),
        }
    }

    pub fn state(path: &Path, base: &str) -> State {
        let text = match read(path) {
            Ok(t) => t,
            Err(e) => return State::Unreadable(e),
        };
        let (rest, found) = without_block(&text);
        if has_own_otel(&rest) {
            State::OtherTelemetry
        } else if found && text.contains(&format!("\"{}/v1/logs\"", base.trim_end_matches('/'))) {
            State::Connected
        } else {
            State::NotConnected
        }
    }

    pub fn connect(path: &Path, base: &str, token: &str) -> io::Result<()> {
        let (mut text, _) = without_block(&read(path).map_err(io::Error::other)?);
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let base = base.trim_end_matches('/');
        // Appended at the end, so no bare top-level keys of the user's fall under [otel].
        text.push_str(&format!(
            "{BEGIN}\n[otel]\nexporter = {{ otlp-http = {{ endpoint = \"{base}/v1/logs\", protocol = \"binary\", headers = {{ \"Authorization\" = \"Bearer {token}\" }} }} }}\n{END}\n"
        ));
        write_atomic(path, &text)
    }

    pub fn disconnect(path: &Path) -> io::Result<()> {
        let (text, _) = without_block(&read(path).map_err(io::Error::other)?);
        write_atomic(path, &text)
    }
}

/// Gemini CLI: the `telemetry` object of `~/.gemini/settings.json`.
mod gemini {
    use super::*;

    pub fn state(path: &Path, base: &str) -> State {
        let settings = match read_json(path) {
            Ok(m) => m,
            Err(e) => return State::Unreadable(e),
        };
        match settings.get("telemetry").and_then(Value::as_object) {
            None => State::NotConnected,
            Some(t) => match t.get("otlpEndpoint").and_then(Value::as_str) {
                Some(e) if is_ours(e, base) => State::Connected,
                // Telemetry switched off with no endpoint is the user's choice too.
                _ => State::OtherTelemetry,
            },
        }
    }

    pub fn connect(path: &Path, base: &str, token: &str) -> io::Result<()> {
        let mut settings = read_json(path).map_err(io::Error::other)?;
        settings.insert(
            "telemetry".into(),
            json!({
                "enabled": true,
                "target": "local",
                "otlpEndpoint": base.trim_end_matches('/'),
                "otlpProtocol": "http",
                "otlpHeaders": {"Authorization": format!("Bearer {token}")},
                "logPrompts": false,
            }),
        );
        write_json(path, settings)
    }

    pub fn disconnect(path: &Path, base: &str) -> io::Result<()> {
        let mut settings = read_json(path).map_err(io::Error::other)?;
        let ours = settings
            .get("telemetry")
            .and_then(|t| t.get("otlpEndpoint"))
            .and_then(Value::as_str)
            .is_some_and(|e| is_ours(e, base));
        if ours {
            settings.remove("telemetry");
        }
        write_json(path, settings)
    }
}
