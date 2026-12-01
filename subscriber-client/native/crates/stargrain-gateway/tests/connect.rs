//! Connecting coding tools by writing their settings files, in a throwaway home folder.

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};
use stargrain_gateway::connect::{connect, disconnect, status, State, Tool};

const BASE: &str = "http://127.0.0.1:4319";

fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stargrain-connect-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn json_at(p: PathBuf) -> Value {
    serde_json::from_str(&fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn tools_that_are_not_installed_are_left_alone() {
    let h = home("absent");
    for t in Tool::ALL {
        assert_eq!(
            connect(t, &h, BASE, "tok").unwrap().state,
            State::NotInstalled
        );
        assert!(!t.config_path(&h).exists());
    }
}

#[test]
fn claude_code_connects_keeps_user_settings_and_disconnects_cleanly() {
    let h = home("claude");
    let path = Tool::ClaudeCode.config_path(&h);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original =
        json!({"theme": "dark", "env": {"MY_VAR": "x", "CLAUDE_CODE_ENABLE_TELEMETRY": "1"}});
    fs::write(&path, original.to_string()).unwrap();

    assert_eq!(
        status(Tool::ClaudeCode, &h, BASE).state,
        State::NotConnected
    );
    assert_eq!(
        connect(Tool::ClaudeCode, &h, BASE, "tok").unwrap().state,
        State::Connected
    );
    let s = json_at(path.clone());
    assert_eq!(s["theme"], "dark");
    assert_eq!(s["env"]["MY_VAR"], "x");
    assert_eq!(
        s["env"]["OTEL_EXPORTER_OTLP_LOGS_ENDPOINT"],
        "http://127.0.0.1:4319/v1/logs"
    );
    assert_eq!(
        s["env"]["OTEL_EXPORTER_OTLP_LOGS_HEADERS"],
        "Authorization=Bearer tok"
    );

    // Reconnecting (every launch) refreshes the token without piling up entries.
    connect(Tool::ClaudeCode, &h, BASE, "tok2").unwrap();
    let s = json_at(path.clone());
    assert_eq!(
        s["env"]["OTEL_EXPORTER_OTLP_LOGS_HEADERS"],
        "Authorization=Bearer tok2"
    );
    assert_eq!(
        s["env"]["STARGRAIN_ADDED"],
        "OTEL_LOGS_EXPORTER,OTEL_EXPORTER_OTLP_LOGS_ENDPOINT,OTEL_EXPORTER_OTLP_LOGS_HEADERS"
    );

    // The user's own CLAUDE_CODE_ENABLE_TELEMETRY was there first, so it stays.
    assert_eq!(
        disconnect(Tool::ClaudeCode, &h, BASE).unwrap().state,
        State::NotConnected
    );
    assert_eq!(json_at(path), original);
}

#[test]
fn claude_code_pointed_here_by_hand_without_a_token_is_repaired() {
    let h = home("claude-hand");
    let path = Tool::ClaudeCode.config_path(&h);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        json!({"env": {"OTEL_LOGS_EXPORTER": "otlp", "OTEL_EXPORTER_OTLP_ENDPOINT": "http://127.0.0.1:4319", "OTEL_EXPORTER_OTLP_PROTOCOL": "http/json"}}).to_string(),
    )
    .unwrap();
    assert_eq!(
        status(Tool::ClaudeCode, &h, BASE).state,
        State::NotConnected
    );
    assert_eq!(
        connect(Tool::ClaudeCode, &h, BASE, "tok").unwrap().state,
        State::Connected
    );
    let env = &json_at(path)["env"];
    assert!(env.get("OTEL_EXPORTER_OTLP_ENDPOINT").is_none());
    assert_eq!(
        env["OTEL_EXPORTER_OTLP_LOGS_HEADERS"],
        "Authorization=Bearer tok"
    );
}

#[test]
fn tools_sending_telemetry_elsewhere_are_not_touched() {
    let h = home("other");
    let claude = Tool::ClaudeCode.config_path(&h);
    let codex = Tool::Codex.config_path(&h);
    let gemini = Tool::GeminiCli.config_path(&h);
    for p in [&claude, &codex, &gemini] {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
    }
    let c = r#"{"env":{"OTEL_EXPORTER_OTLP_ENDPOINT":"https://collector.example.com"}}"#;
    let x = "model = \"o5\"\n[otel]\nexporter = \"none\"\n";
    let g = r#"{"telemetry":{"enabled":true,"target":"gcp"}}"#;
    fs::write(&claude, c).unwrap();
    fs::write(&codex, x).unwrap();
    fs::write(&gemini, g).unwrap();
    for t in Tool::ALL {
        assert_eq!(
            connect(t, &h, BASE, "tok").unwrap().state,
            State::OtherTelemetry
        );
    }
    assert_eq!(fs::read_to_string(claude).unwrap(), c);
    assert_eq!(fs::read_to_string(codex).unwrap(), x);
    assert_eq!(fs::read_to_string(gemini).unwrap(), g);
}

#[test]
fn unreadable_settings_are_never_rewritten() {
    let h = home("broken");
    let path = Tool::GeminiCli.config_path(&h);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text = "{ // a comment\n \"theme\": \"x\" }";
    fs::write(&path, text).unwrap();
    assert!(matches!(
        connect(Tool::GeminiCli, &h, BASE, "tok").unwrap().state,
        State::Unreadable(_)
    ));
    assert_eq!(fs::read_to_string(path).unwrap(), text);
}

#[test]
fn codex_block_is_appended_and_removed_exactly() {
    let h = home("codex");
    let path = Tool::Codex.config_path(&h);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original = "model = \"o5\"\n\n[projects.\"/tmp/x\"]\ntrust_level = \"trusted\"";
    fs::write(&path, original).unwrap();

    assert_eq!(
        connect(Tool::Codex, &h, BASE, "tok").unwrap().state,
        State::Connected
    );
    connect(Tool::Codex, &h, BASE, "tok2").unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("[otel]").count(), 1);
    assert!(text.contains("endpoint = \"http://127.0.0.1:4319/v1/logs\""));
    assert!(text.contains("\"Bearer tok2\""));
    assert!(text.starts_with(original));

    assert_eq!(
        disconnect(Tool::Codex, &h, BASE).unwrap().state,
        State::NotConnected
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), format!("{original}\n"));
}

#[test]
fn gemini_cli_connects_without_logging_prompts_and_disconnects() {
    let h = home("gemini");
    fs::create_dir_all(h.join(".gemini")).unwrap();
    let path = Tool::GeminiCli.config_path(&h);

    assert_eq!(
        connect(Tool::GeminiCli, &h, BASE, "tok").unwrap().state,
        State::Connected
    );
    let t = &json_at(path.clone())["telemetry"];
    assert_eq!(t["otlpEndpoint"], BASE);
    assert_eq!(t["otlpProtocol"], "http");
    assert_eq!(t["otlpHeaders"]["Authorization"], "Bearer tok");
    assert_eq!(t["logPrompts"], false);

    assert_eq!(
        disconnect(Tool::GeminiCli, &h, BASE).unwrap().state,
        State::NotConnected
    );
    assert_eq!(json_at(path), json!({}));
}

#[test]
fn reconnecting_with_nothing_changed_leaves_the_file_untouched() {
    let h = home("idempotent");
    fs::create_dir_all(h.join(".claude")).unwrap();
    let path = Tool::ClaudeCode.config_path(&h);
    connect(Tool::ClaudeCode, &h, BASE, "tok").unwrap();
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    connect(Tool::ClaudeCode, &h, BASE, "tok").unwrap();
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
}
