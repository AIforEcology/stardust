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
