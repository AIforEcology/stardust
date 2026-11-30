//! OTLP/HTTP JSON logs → measured usage (native-clients.md §4.3).
//!
//! Claude Code exports one log event per model request, `claude_code.api_request`, with `model`,
//! `input_tokens` (excluding cache), `output_tokens`, `cache_read_tokens` and
//! `cache_creation_tokens`. **To verify on a live export:** these names come from Claude Code's
//! monitoring documentation (checked 2026-11-30, partly from a summary of the page). Codex CLI and
//! Gemini CLI mappings are added once their event names are confirmed.
//!
//! OTLP JSON encodes 64-bit integers as strings, so numbers are read from either form.

use serde_json::Value;
use stargrain_core::extract::{Provider, Usage};

/// The value of an OTLP `AnyValue` as a string or number.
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

fn attr_u64(attrs: &[Value], key: &str) -> u64 {
    match attr(attrs, key) {
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        Some(v) => v.as_f64(),
        None => None,
    }
    .filter(|f| f.is_finite() && *f > 0.0)
    .map_or(0, |f| f as u64)
}

fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// Whether a log record is Claude Code's per-request event.
fn is_claude_api_request(record: &Value, attrs: &[Value]) -> bool {
    let named = |s: &str| s == "claude_code.api_request" || s == "api_request";
    attr_str(attrs, "event.name").is_some_and(|n| named(&n))
        || record
            .get("eventName")
            .and_then(Value::as_str)
            .is_some_and(named)
        || record
            .get("body")
            .and_then(any_value)
            .and_then(Value::as_str)
            .is_some_and(named)
}

/// Usage records in an OTLP logs export (`ExportLogsServiceRequest`, JSON encoding).
pub fn usage_from_logs(doc: &Value) -> Vec<Usage> {
    let mut out = Vec::new();
    for rl in array(doc, "resourceLogs") {
        for sl in array(rl, "scopeLogs") {
            for record in array(sl, "logRecords") {
                let attrs = array(record, "attributes");
                if !is_claude_api_request(record, attrs) {
                    continue;
                }
                let cache_read = attr_u64(attrs, "cache_read_tokens");
                let cache_write = attr_u64(attrs, "cache_creation_tokens");
                out.push(Usage {
                    provider: Provider::Anthropic,
                    model: attr_str(attrs, "model").unwrap_or_else(|| "unknown".into()),
                    // As for the Messages API: input excludes cache reads and writes, so add them back.
                    tokens_in: attr_u64(attrs, "input_tokens") + cache_read + cache_write,
                    tokens_out: attr_u64(attrs, "output_tokens"),
                    tokens_cached_in: (cache_read > 0).then_some(cache_read),
                });
            }
        }
    }
    out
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
        let doc = json!({"resourceLogs": [{
            "resource": {"attributes": [kv("service.name", json!({"stringValue": "claude-code"}))]},
            "scopeLogs": [{"logRecords": [
                {"body": {"stringValue": "claude_code.api_request"}, "attributes": [
                    kv("event.name", json!({"stringValue": "api_request"})),
                    kv("model", json!({"stringValue": "claude-sonnet-5-5"})),
                    kv("input_tokens", json!({"intValue": "12"})),
                    kv("output_tokens", json!({"intValue": 300})),
                    kv("cache_read_tokens", json!({"stringValue": "1000"})),
                    kv("cache_creation_tokens", json!({"intValue": "50"})),
                    kv("cost_usd", json!({"doubleValue": 0.0123})),
                ]},
                {"body": {"stringValue": "claude_code.tool_result"}, "attributes": [kv("event.name", json!({"stringValue": "tool_result"}))]},
            ]}]
        }]});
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
    }
}
