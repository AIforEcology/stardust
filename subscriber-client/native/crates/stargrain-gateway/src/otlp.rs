//! OTLP logs → measured usage, for AI coding tools that export OpenTelemetry (native-clients.md §4.3).
//!
//! Each tool logs one event per model response with its token counts. The names below were read
//! from each tool's source code on 2026-12-01:
//!
//! | Tool | Event | Tokens in | Tokens out | Provider |
//! |---|---|---|---|---|
//! | Claude Code (2.1.333) | `api_request` / `claude_code.api_request` | `input_tokens` + `cache_read_tokens` + `cache_creation_tokens` (input excludes cache, as in the Messages API) | `output_tokens` | anthropic |
//! | Gemini CLI (`packages/core/src/telemetry/types.ts`) | `gemini_cli.api_response` | `input_token_count` + `tool_token_count` | `output_token_count` + `thoughts_token_count` | google |
//! | Codex CLI (`codex-rs/otel/src/events/session_telemetry.rs`) | `codex.sse_event` with `event.kind = response.completed` | `input_token_count` (includes cached, as in the Responses API) | `output_token_count` (includes reasoning) | openai |
//!
//! These are the same counting rules as [`stargrain_core::extract`] uses for the APIs themselves.
//! Only the model and the counts are read; every other attribute (user IDs, emails, prompts if a
//! tool logs them) is ignored and never stored. OTLP JSON encodes 64-bit integers as strings, and
//! Codex formats some counts as text, so numbers are read from either form.

use serde_json::Value;
use stargrain_core::extract::{Provider, Usage};

/// The value of an OTLP `AnyValue`.
fn any_value(v: &Value) -> Option<&Value> {
    ["stringValue", "intValue", "doubleValue", "boolValue"]
        .iter()
        .find_map(|k| v.get(*k))
}

fn attr<'a>(attrs: &'a [Value], key: &str) -> Option<&'a Value> {
    attrs
        .iter()
        .find(|a| a.get("key").and_then(Value::as_str) == Some(key))
        .and_then(|a| any_value(a.get("value")?))
}

fn attr_str(attrs: &[Value], key: &str) -> Option<String> {
    match attr(attrs, key)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// A count, or `None` if the attribute is missing or isn't a number.
fn attr_count(attrs: &[Value], key: &str) -> Option<u64> {
    let f = match attr(attrs, key)? {
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        v => v.as_f64()?,
    };
    Some(if f.is_finite() && f > 0.0 {
        f as u64
    } else {
        0
    })
}

fn count(attrs: &[Value], key: &str) -> u64 {
    attr_count(attrs, key).unwrap_or(0)
}

fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// The record's event name: the `event.name` attribute, OTLP's `eventName` field, or the body.
fn event_name(record: &Value, attrs: &[Value]) -> Option<String> {
    attr_str(attrs, "event.name")
        .or_else(|| {
            record
                .get("eventName")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .or_else(|| {
            record
                .get("body")
                .and_then(any_value)
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
}

fn usage(
    provider: Provider,
    attrs: &[Value],
    tokens_in: u64,
    tokens_out: u64,
    cached: u64,
) -> Usage {
    Usage {
        provider,
        model: attr_str(attrs, "model").unwrap_or_else(|| "unknown".into()),
        tokens_in,
        tokens_out,
        tokens_cached_in: (cached > 0).then_some(cached),
    }
}

/// Usage from one log record, if it is one of the known per-response events.
fn record_usage(record: &Value) -> Option<Usage> {
    let attrs = array(record, "attributes");
    match event_name(record, attrs)?.as_str() {
        "claude_code.api_request" | "api_request" => {
            let (read, write) = (
                count(attrs, "cache_read_tokens"),
                count(attrs, "cache_creation_tokens"),
            );
            Some(usage(
                Provider::Anthropic,
                attrs,
                count(attrs, "input_tokens") + read + write,
                count(attrs, "output_tokens"),
                read,
            ))
        }
        "gemini_cli.api_response" => {
            // Errors are logged as a separate event; skip a response that isn't a success anyway.
            if attr_count(attrs, "status_code").is_some_and(|s| !(200..300).contains(&s)) {
                return None;
            }
            Some(usage(
                Provider::Google,
                attrs,
                count(attrs, "input_token_count") + count(attrs, "tool_token_count"),
                count(attrs, "output_token_count") + count(attrs, "thoughts_token_count"),
                count(attrs, "cached_content_token_count"),
            ))
        }
        "codex.sse_event" => {
            // Only the completed response carries usage; a failed completion logs no counts.
            if attr_str(attrs, "event.kind").as_deref() != Some("response.completed") {
                return None;
            }
            let tokens_in = attr_count(attrs, "input_token_count")?;
            Some(usage(
                Provider::Openai,
                attrs,
                tokens_in,
                count(attrs, "output_token_count"),
                count(attrs, "cached_token_count"),
            ))
        }
        _ => None,
    }
}

/// Usage records in an OTLP logs export (`ExportLogsServiceRequest` in its JSON shape; protobuf is
/// converted to that shape first by [`crate::protobuf`]).
pub fn usage_from_logs(doc: &Value) -> Vec<Usage> {
    array(doc, "resourceLogs")
        .iter()
        .flat_map(|rl| array(rl, "scopeLogs"))
        .flat_map(|sl| array(sl, "logRecords"))
        .filter_map(record_usage)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kv(k: &str, v: Value) -> Value {
        json!({"key": k, "value": v})
    }

    #[test]
    fn claude_code_api_requests_become_usage() {
        let doc = json!({"resourceLogs": [{"scopeLogs": [{"logRecords": [
            {"body": {"stringValue": "claude_code.api_request"}, "attributes": [
                kv("event.name", json!({"stringValue": "api_request"})),
                kv("model", json!({"stringValue": "claude-sonnet-5-5"})),
                kv("input_tokens", json!({"intValue": "12"})),
                kv("output_tokens", json!({"intValue": 300})),
                kv("cache_read_tokens", json!({"stringValue": "1000"})),
                kv("cache_creation_tokens", json!({"intValue": "50"})),
            ]},
            {"attributes": [kv("event.name", json!({"stringValue": "tool_result"}))]},
        ]}]}]});
        let u = usage_from_logs(&doc);
        assert_eq!(u.len(), 1, "only api_request events count");
        assert_eq!(
            (
                u[0].model.as_str(),
                u[0].tokens_in,
                u[0].tokens_out,
                u[0].tokens_cached_in
            ),
            ("claude-sonnet-5-5", 1062, 300, Some(1000))
        );
    }

    #[test]
    fn other_exports_are_ignored() {
        assert!(usage_from_logs(&json!({})).is_empty());
        assert!(usage_from_logs(&json!({"resourceLogs": [{"scopeLogs": [{"logRecords": [{"body": {"stringValue": "hello"}}]}]}]})).is_empty());
        // A Gemini response with an error status isn't usage.
        let err = json!({"resourceLogs": [{"scopeLogs": [{"logRecords": [{"attributes": [
            kv("event.name", json!({"stringValue": "gemini_cli.api_response"})),
            kv("status_code", json!({"intValue": "429"})),
            kv("input_token_count", json!({"intValue": "5"})),
        ]}]}]}]});
        assert!(usage_from_logs(&err).is_empty());
    }
}
