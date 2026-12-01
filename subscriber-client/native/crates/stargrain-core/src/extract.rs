//! Token usage from provider API responses (Measured tier, spec §12.2–§12.4). Mirrors
//! `sdk-js/src/extract.ts`, so the gateway, the SDKs and the CLI count tokens the same way.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Anthropic,
    Openai,
    Google,
    /// Local models served by Ollama (not in the JS SDK).
    Ollama,
}

impl Provider {
    pub fn slug(self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
            Provider::Openai => "openai",
            Provider::Google => "google",
            Provider::Ollama => "ollama",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "anthropic" => Provider::Anthropic,
            "openai" => Provider::Openai,
            "google" | "gemini" => Provider::Google,
            "ollama" => Provider::Ollama,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub provider: Provider,
    pub model: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_cached_in: Option<u64>,
}

/// The first of `names` present and non-null on `obj`.
fn get<'a>(obj: &'a Value, names: &[&str]) -> Option<&'a Value> {
    let map = obj.as_object()?;
    names
        .iter()
        .find_map(|n| map.get(*n).filter(|v| !v.is_null()))
}

fn num(v: Option<&Value>) -> u64 {
    v.and_then(Value::as_f64)
        .filter(|f| f.is_finite() && *f > 0.0)
        .map_or(0, |f| f as u64)
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn nonzero(n: u64) -> Option<u64> {
    (n > 0).then_some(n)
}

/// Anthropic Messages API. `input_tokens` excludes cache reads and writes, so they are added back.
pub fn from_anthropic(response: &Value, model: Option<&str>) -> Option<Usage> {
    let usage = get(response, &["usage"])?;
    let cache_read = num(get(usage, &["cache_read_input_tokens"]));
    let cache_write = num(get(usage, &["cache_creation_input_tokens"]));
    Some(Usage {
        provider: Provider::Anthropic,
        model: text(get(response, &["model"]))
            .or(model.map(str::to_owned))
            .unwrap_or_else(|| "unknown".into()),
        tokens_in: num(get(usage, &["input_tokens"])) + cache_read + cache_write,
        tokens_out: num(get(usage, &["output_tokens"])),
        tokens_cached_in: nonzero(cache_read),
    })
}

/// OpenAI Chat Completions (`prompt_tokens`) or Responses API (`input_tokens`). Cached and
/// reasoning tokens are already in the totals.
pub fn from_openai(response: &Value, model: Option<&str>) -> Option<Usage> {
    let usage = get(response, &["usage"])?;
    let chat = get(usage, &["prompt_tokens"]).is_some();
    let details = get(
        usage,
        &[if chat {
            "prompt_tokens_details"
        } else {
            "input_tokens_details"
        }],
    );
    let cached = details.map_or(0, |d| num(get(d, &["cached_tokens"])));
    Some(Usage {
        provider: Provider::Openai,
        model: text(get(response, &["model"]))
            .or(model.map(str::to_owned))
            .unwrap_or_else(|| "unknown".into()),
        tokens_in: num(get(
            usage,
            &[if chat {
                "prompt_tokens"
            } else {
                "input_tokens"
            }],
        )),
        tokens_out: num(get(
            usage,
            &[if chat {
                "completion_tokens"
            } else {
                "output_tokens"
            }],
        )),
        tokens_cached_in: nonzero(cached),
    })
}

/// Gemini API / Vertex AI `usageMetadata`. Thinking tokens bill as output.
pub fn from_gemini(response: &Value, model: Option<&str>) -> Option<Usage> {
    let meta = get(response, &["usageMetadata", "usage_metadata"])?;
    let cached = num(get(
        meta,
        &["cachedContentTokenCount", "cached_content_token_count"],
    ));
    Some(Usage {
        provider: Provider::Google,
        model: text(get(response, &["modelVersion", "model_version"]))
            .or(model.map(str::to_owned))
            .unwrap_or_else(|| "unknown".into()),
        tokens_in: num(get(meta, &["promptTokenCount", "prompt_token_count"]))
            + num(get(
                meta,
                &["toolUsePromptTokenCount", "tool_use_prompt_token_count"],
            )),
        tokens_out: num(get(
            meta,
            &["candidatesTokenCount", "candidates_token_count"],
        )) + num(get(meta, &["thoughtsTokenCount", "thoughts_token_count"])),
        tokens_cached_in: nonzero(cached),
    })
}

/// Ollama `/api/chat` and `/api/generate` final responses: `prompt_eval_count` and `eval_count`.
pub fn from_ollama(response: &Value, model: Option<&str>) -> Option<Usage> {
    let tokens_in = get(response, &["prompt_eval_count"]);
    let tokens_out = get(response, &["eval_count"]);
    if tokens_in.is_none() && tokens_out.is_none() {
        return None;
    }
    Some(Usage {
        provider: Provider::Ollama,
        model: text(get(response, &["model"]))
            .or(model.map(str::to_owned))
            .unwrap_or_else(|| "unknown".into()),
        tokens_in: num(tokens_in),
        tokens_out: num(tokens_out),
        tokens_cached_in: None,
    })
}

pub fn detect_provider(response: &Value) -> Option<Provider> {
    if !response.is_object() {
        return None;
    }
    if get(response, &["usageMetadata", "usage_metadata"]).is_some() {
        return Some(Provider::Google);
    }
    let usage = get(response, &["usage"]);
    let object = get(response, &["object"]).and_then(Value::as_str);
    let has = |name: &str| usage.is_some_and(|u| get(u, &[name]).is_some());
    if has("prompt_tokens") || object == Some("chat.completion") || object == Some("response") {
        return Some(Provider::Openai);
    }
    if get(response, &["type"]).and_then(Value::as_str) == Some("message")
        || has("cache_read_input_tokens")
    {
        return Some(Provider::Anthropic);
    }
    if get(response, &["eval_count"]).is_some() {
        return Some(Provider::Ollama);
    }
    None
}

/// Usage from a response, detecting the provider when it isn't given.
pub fn extract(response: &Value, provider: Option<Provider>, model: Option<&str>) -> Option<Usage> {
    match provider.or_else(|| detect_provider(response))? {
        Provider::Anthropic => from_anthropic(response, model),
        Provider::Openai => from_openai(response, model),
        Provider::Google => from_gemini(response, model),
        Provider::Ollama => from_ollama(response, model),
    }
}

/// Token usage from a streamed response, fed one event at a time (the gateway's tap).
///
/// | Provider | Stream | Where usage is |
/// |---|---|---|
/// | Anthropic | SSE | `message_start.message.usage` (input, cache), then `message_delta.usage.output_tokens` (cumulative) |
/// | OpenAI Chat Completions | SSE | A final chunk with `usage`, only when the request set `stream_options.include_usage` |
/// | OpenAI Responses | SSE | `response.completed`'s `response.usage` |
/// | Gemini | SSE (`alt=sse`) or a JSON array | `usageMetadata` on chunks; the last one is cumulative |
/// | Ollama | NDJSON | The final line (`done: true`): `prompt_eval_count`, `eval_count` |
#[derive(Debug, Clone)]
pub struct StreamUsage {
    provider: Provider,
    model: Option<String>,
    tokens_in: u64,
    tokens_out: u64,
    cached_in: u64,
    seen: bool,
}

impl StreamUsage {
    pub fn new(provider: Provider, model_hint: Option<&str>) -> Self {
        Self {
            provider,
            model: model_hint.map(str::to_owned),
            tokens_in: 0,
            tokens_out: 0,
            cached_in: 0,
            seen: false,
        }
    }

    fn set_model(&mut self, v: Option<&Value>) {
        if let Some(m) = text(v) {
            self.model = Some(m);
        }
    }

    /// Feed one parsed event payload (an SSE `data:` JSON, an NDJSON line, or a JSON-array element).
    pub fn feed(&mut self, event: &Value) {
        match self.provider {
            Provider::Anthropic => match get(event, &["type"]).and_then(Value::as_str) {
                Some("message_start") => {
                    if let Some(msg) = get(event, &["message"]) {
                        self.set_model(get(msg, &["model"]));
                        if let Some(u) = from_anthropic(msg, None) {
                            self.tokens_in = u.tokens_in;
                            self.tokens_out = self.tokens_out.max(u.tokens_out);
                            self.cached_in = u.tokens_cached_in.unwrap_or(0);
                            self.seen = true;
                        }
                    }
                }
                Some("message_delta") => {
                    if let Some(u) = get(event, &["usage"]) {
                        // Cumulative output; newer API versions may also restate input here.
                        self.tokens_out = num(get(u, &["output_tokens"])).max(self.tokens_out);
                        let restated = num(get(u, &["input_tokens"]))
                            + num(get(u, &["cache_read_input_tokens"]))
                            + num(get(u, &["cache_creation_input_tokens"]));
                        self.tokens_in = self.tokens_in.max(restated);
                        self.seen = true;
                    }
                }
                _ => {}
            },
            Provider::Openai => {
                // Responses API: the completed event carries the whole response.
                if get(event, &["type"]).and_then(Value::as_str) == Some("response.completed") {
                    if let Some(u) = get(event, &["response"]).and_then(|r| from_openai(r, None)) {
                        self.take(u);
                    }
                    return;
                }
                self.set_model(get(event, &["model"]));
                if get(event, &["usage"]).is_some() {
                    if let Some(u) = from_openai(event, None) {
                        self.take(u);
                    }
                }
            }
            Provider::Google => {
                self.set_model(get(event, &["modelVersion", "model_version"]));
                if let Some(u) = from_gemini(event, None) {
                    self.take(u);
                }
            }
            Provider::Ollama => {
                self.set_model(get(event, &["model"]));
                if get(event, &["done"]).and_then(Value::as_bool) == Some(true) {
                    if let Some(u) = from_ollama(event, None) {
                        self.take(u);
                    }
                }
            }
        }
    }

    fn take(&mut self, u: Usage) {
        if u.model != "unknown" {
            self.model = Some(u.model);
        }
        self.tokens_in = u.tokens_in;
        self.tokens_out = u.tokens_out;
        self.cached_in = u.tokens_cached_in.unwrap_or(0);
        self.seen = true;
    }

    /// The usage seen, or `None` if the stream carried none (for example an OpenAI chat stream
    /// without `include_usage`).
    pub fn finish(self) -> Option<Usage> {
        self.seen.then(|| Usage {
            provider: self.provider,
            model: self.model.unwrap_or_else(|| "unknown".into()),
            tokens_in: self.tokens_in,
            tokens_out: self.tokens_out,
            tokens_cached_in: nonzero(self.cached_in),
        })
    }
}

/// Splits a byte stream into SSE `data:` payloads (or NDJSON lines) as bytes arrive, so a
/// response can be measured while it streams through unchanged.
#[derive(Debug, Default)]
pub struct LineSplitter {
    buf: Vec<u8>,
}

impl LineSplitter {
    /// Feed bytes; returns complete JSON payloads found in them.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Value> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            if let Some(v) = Self::parse_line(&line) {
                out.push(v);
            }
        }
        out
    }

    /// The last line, if the stream ended without a newline.
    pub fn finish(&mut self) -> Option<Value> {
        let line = std::mem::take(&mut self.buf);
        Self::parse_line(&line)
    }

    fn parse_line(line: &[u8]) -> Option<Value> {
        let s = std::str::from_utf8(line).ok()?.trim();
        let payload = s.strip_prefix("data:").map(str::trim).unwrap_or(s);
        if payload.is_empty() || payload == "[DONE]" || !payload.starts_with('{') {
            return None;
        }
        serde_json::from_str(payload).ok()
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use serde_json::json;

    fn run(provider: Provider, body: &str) -> Option<Usage> {
        let mut acc = StreamUsage::new(provider, None);
        let mut split = LineSplitter::default();
        // Feed in awkward chunks, as a network would.
        for chunk in body.as_bytes().chunks(7) {
            for v in split.push(chunk) {
                acc.feed(&v);
            }
        }
        if let Some(v) = split.finish() {
            acc.feed(&v);
        }
        acc.finish()
    }

    #[test]
    fn anthropic_sse() {
        let body = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-sonnet-5-5\",\"usage\":{\"input_tokens\":25,\"cache_read_input_tokens\":100,\"output_tokens\":1}}}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"Hi\"}}\n\n\
event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":15}}\n\n\
event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        let u = run(Provider::Anthropic, body).unwrap();
        assert_eq!(
            (
                u.model.as_str(),
                u.tokens_in,
                u.tokens_out,
                u.tokens_cached_in
            ),
            ("claude-sonnet-5-5", 125, 15, Some(100))
        );
    }

    #[test]
    fn openai_chat_stream_with_and_without_usage() {
        let with = "data: {\"model\":\"gpt-5.6\",\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\n\
data: {\"model\":\"gpt-5.6\",\"choices\":[],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":3}}\n\ndata: [DONE]\n\n";
        let u = run(Provider::Openai, with).unwrap();
        assert_eq!(
            (u.model.as_str(), u.tokens_in, u.tokens_out),
            ("gpt-5.6", 9, 3)
        );
        let without = "data: {\"model\":\"gpt-5.6\",\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\ndata: [DONE]\n\n";
        assert_eq!(run(Provider::Openai, without), None);
    }

    #[test]
    fn openai_responses_stream() {
        let body = format!(
            "event: response.created\ndata: {}\n\nevent: response.completed\ndata: {}\n\n",
            json!({"type": "response.created", "response": {"model": "gpt-5.6"}}),
            json!({"type": "response.completed", "response": {"object": "response", "model": "gpt-5.6", "usage": {"input_tokens": 40, "output_tokens": 60}}})
        );
        let u = run(Provider::Openai, &body).unwrap();
        assert_eq!((u.tokens_in, u.tokens_out), (40, 60));
    }

    #[test]
    fn gemini_sse_takes_the_last_cumulative_usage() {
        let body = format!(
            "data: {}\r\n\r\ndata: {}\r\n\r\n",
            json!({"modelVersion": "gemini-3-pro", "usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 2}}),
            json!({"modelVersion": "gemini-3-pro", "usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 30, "thoughtsTokenCount": 5}})
        );
        let u = run(Provider::Google, &body).unwrap();
        assert_eq!(
            (u.model.as_str(), u.tokens_in, u.tokens_out),
            ("gemini-3-pro", 10, 35)
        );
    }

    #[test]
    fn ollama_ndjson() {
        let body = format!(
            "{}\n{}",
            json!({"model": "llama3.3", "message": {"content": "Hi"}, "done": false}),
            json!({"model": "llama3.3", "done": true, "prompt_eval_count": 26, "eval_count": 290})
        );
        let u = run(Provider::Ollama, &body).unwrap();
        assert_eq!(
            (u.model.as_str(), u.tokens_in, u.tokens_out),
            ("llama3.3", 26, 290)
        );
    }
}
