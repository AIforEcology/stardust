//! Request handling: the API proxy with its usage tap, the OTLP receiver and the health check.

use std::io::{Read, Write};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use stargrain_core::extract::{extract, LineSplitter, Provider, StreamUsage, Usage};

use crate::{otlp, Route, Stats};

/// Largest request body forwarded, and largest JSON response buffered to read usage from.
const MAX_REQUEST_BYTES: usize = 64 << 20;
const MAX_BUFFERED_RESPONSE: usize = 32 << 20;

pub(crate) struct Context {
    pub port: u16,
    pub routes: Vec<Route>,
    pub otlp_token: Option<String>,
    pub usage_tx: Sender<Usage>,
    pub stats: Arc<Stats>,
    pub agent: ureq::Agent,
}

pub(crate) fn upstream_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(30)))
        // Streamed replies can run for minutes: no overall timeout.
        .timeout_global(None)
        .build()
        .into()
}

fn header(req: &tiny_http::Request, name: &str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_owned())
}

fn respond_json(req: tiny_http::Request, status: u16, body: Value) {
    let h =
        tiny_http::Header::from_bytes("content-type", "application/json").expect("valid header");
    let _ = req.respond(
        tiny_http::Response::from_string(body.to_string())
            .with_status_code(status)
            .with_header(h),
    );
}

/// Refuse anything that isn't a local program talking to us by our own name: a web page (it
/// sends `Origin`) or a DNS-rebinding page (a foreign `Host`).
fn allowed(ctx: &Context, req: &tiny_http::Request) -> bool {
    if header(req, "origin").is_some() {
        return false;
    }
    let host = header(req, "host").unwrap_or_default().to_ascii_lowercase();
    let port = ctx.port;
    [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ]
    .contains(&host)
}

pub(crate) fn handle(ctx: &Context, mut req: tiny_http::Request) {
    if !allowed(ctx, &req) {
        ctx.stats.refused.fetch_add(1, Ordering::Relaxed);
        return respond_json(
            req,
            403,
            json!({"error": "Stargrain gateway accepts local programs only"}),
        );
    }
    let url = req.url().to_owned();
    let path = url.split('?').next().unwrap_or("").to_owned();
    match (req.method().as_str(), path.as_str()) {
        ("GET", "/healthz") => {
            let s = &ctx.stats;
            let body = json!({
                "ok": true, "service": "stargrain-gateway",
                "measured": s.measured.load(Ordering::Relaxed), "unmetered": s.unmetered.load(Ordering::Relaxed),
                "otlp_records": s.otlp_records.load(Ordering::Relaxed), "refused": s.refused.load(Ordering::Relaxed),
                "routes": ctx.routes.iter().map(|r| format!("/{}", r.prefix)).collect::<Vec<_>>(),
            });
            respond_json(req, 200, body)
        }
        ("POST", "/v1/logs") | ("POST", "/v1/metrics") | ("POST", "/v1/traces") => {
            receive_otlp(ctx, req, &path)
        }
        _ => {
            let Some((route, rest)) = ctx.routes.iter().find_map(|r| {
                let p = format!("/{}", r.prefix);
                url.strip_prefix(&p)
                    .filter(|rest| {
                        rest.is_empty() || rest.starts_with('/') || rest.starts_with('?')
                    })
                    .map(|rest| (r, rest.to_owned()))
            }) else {
                return respond_json(
                    req,
                    404,
                    json!({"error": "unknown route; use /anthropic, /openai, /gemini or /ollama"}),
                );
            };
            let mut body = Vec::new();
            if req
                .as_reader()
                .take(MAX_REQUEST_BYTES as u64 + 1)
                .read_to_end(&mut body)
                .is_err()
                || body.len() > MAX_REQUEST_BYTES
            {
                return respond_json(req, 413, json!({"error": "request too large"}));
            }
            forward(ctx, req, route, &rest, body)
        }
    }
}

fn receive_otlp(ctx: &Context, mut req: tiny_http::Request, path: &str) {
    if let Some(token) = &ctx.otlp_token {
        if header(&req, "authorization").as_deref() != Some(format!("Bearer {token}").as_str()) {
            ctx.stats.refused.fetch_add(1, Ordering::Relaxed);
            return respond_json(
                req,
                401,
                json!({"error": "missing or wrong Authorization header"}),
            );
        }
    }
    let ctype = header(&req, "content-type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let protobuf = ctype.contains("protobuf");
    if !protobuf && !ctype.contains("json") {
        return respond_json(
            req,
            415,
            json!({"error": "send OTLP/HTTP as JSON or protobuf"}),
        );
    }
    let gzip = header(&req, "content-encoding").is_some_and(|e| e.eq_ignore_ascii_case("gzip"));
    let mut body = Vec::new();
    let limit = MAX_REQUEST_BYTES as u64 + 1;
    let read = if gzip {
        // Bounded after decompression too, so a small compressed body can't expand without limit.
        flate2::read::GzDecoder::new(req.as_reader())
            .take(limit)
            .read_to_end(&mut body)
    } else {
        req.as_reader().take(limit).read_to_end(&mut body)
    };
    if read.is_err() {
        return respond_json(req, 400, json!({"error": "unreadable body"}));
    }
    if body.len() > MAX_REQUEST_BYTES {
        return respond_json(req, 413, json!({"error": "request too large"}));
    }
    // Metrics and traces are accepted and ignored, so exporters configured for them don't error.
    if path == "/v1/logs" {
        let doc = if protobuf {
            crate::protobuf::logs_request_to_json(&body).map_err(|e| e.0.to_owned())
        } else {
            serde_json::from_slice::<Value>(&body).map_err(|e| e.to_string())
        };
        let doc = match doc {
            Ok(d) => d,
            Err(e) => {
                return respond_json(
                    req,
                    400,
                    json!({"error": format!("not an OTLP logs export: {e}")}),
                )
            }
        };
        for usage in otlp::usage_from_logs(&doc) {
            ctx.stats.otlp_records.fetch_add(1, Ordering::Relaxed);
            let _ = ctx.usage_tx.send(usage);
        }
    }
    // OTLP answers in the request's encoding: an empty Export*ServiceResponse.
    if protobuf {
        let h = tiny_http::Header::from_bytes("content-type", "application/x-protobuf")
            .expect("valid header");
        let _ = req.respond(tiny_http::Response::from_data(Vec::new()).with_header(h));
    } else {
        respond_json(req, 200, json!({}));
    }
}

/// Model named in the request, used when the response doesn't name one: the JSON body's `model`,
/// or Gemini's `/models/<model>:<method>` path.
fn model_hint(rest: &str, body: &[u8]) -> Option<String> {
    if let Some(m) = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("model")?.as_str().map(str::to_owned))
    {
        return Some(m);
    }
    let after = rest.split('?').next()?.split("/models/").nth(1)?;
    Some(after.split([':', '/']).next()?.to_owned()).filter(|m| !m.is_empty())
}

const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "host",
    "content-length",
];

fn forward(ctx: &Context, req: tiny_http::Request, route: &Route, rest: &str, body: Vec<u8>) {
    let url = format!("{}{}", route.upstream, rest);
    let hint = model_hint(rest, &body);
    let mut builder = ureq::http::Request::builder()
        .method(req.method().as_str())
        .uri(&url);
    for h in req.headers() {
        let name = h.field.as_str().as_str().to_ascii_lowercase();
        if HOP_BY_HOP.contains(&name.as_str()) || name == "accept-encoding" {
            continue;
        }
        builder = builder.header(name, h.value.as_str());
    }
    // Uncompressed responses, so usage can be read; bodies pass through byte for byte either way.
    builder = builder.header("accept-encoding", "identity");
    let result = if body.is_empty() {
        builder
            .body(())
            .map_err(|e| e.to_string())
            .and_then(|r| ctx.agent.run(r).map_err(|e| e.to_string()))
    } else {
        builder
            .body(body)
            .map_err(|e| e.to_string())
            .and_then(|r| ctx.agent.run(r).map_err(|e| e.to_string()))
    };
    let resp = match result {
        Ok(r) => r,
        Err(e) => {
            return respond_json(
                req,
                502,
                json!({"error": format!("upstream unreachable: {e}")}),
            )
        }
    };

    let status = resp.status();
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mode = if !status.is_success() {
        Tap::Off
    } else if ctype.contains("event-stream") || ctype.contains("ndjson") {
        Tap::Stream {
            split: LineSplitter::default(),
            acc: StreamUsage::new(route.provider, hint.as_deref()),
        }
    } else if ctype.contains("json") {
        Tap::Buffer {
            buf: Vec::new(),
            provider: route.provider,
            hint,
        }
    } else {
        Tap::Off
    };

    let mut head = format!(
        "HTTP/1.1 {} {}\r\n",
        status.as_u16(),
        status.canonical_reason().unwrap_or("")
    );
    for (name, value) in resp.headers() {
        if HOP_BY_HOP.contains(&name.as_str()) {
            continue;
        }
        if let Ok(v) = value.to_str() {
            head.push_str(&format!("{name}: {v}\r\n"));
        }
    }
    head.push_str("transfer-encoding: chunked\r\nconnection: close\r\n\r\n");

    let mut tap = Tapped {
        mode,
        stats: ctx.stats.clone(),
        tx: ctx.usage_tx.clone(),
        done: false,
    };
    let mut reader = resp.into_body().into_reader();
    let mut out = req.into_writer();
    if out
        .write_all(head.as_bytes())
        .and_then(|_| out.flush())
        .is_err()
    {
        return;
    }
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        tap.push(&buf[..n]);
        // One chunk per read, flushed at once, so streamed tokens reach the app without delay.
        let chunk = [format!("{n:x}\r\n").as_bytes(), &buf[..n], b"\r\n"].concat();
        if out.write_all(&chunk).and_then(|_| out.flush()).is_err() {
            break; // the app went away; usage seen so far is still recorded
        }
    }
    let _ = out.write_all(b"0\r\n\r\n").and_then(|_| out.flush());
    tap.finish();
}

enum Tap {
    Off,
    Stream {
        split: LineSplitter,
        acc: StreamUsage,
    },
    Buffer {
        buf: Vec<u8>,
        provider: Provider,
        hint: Option<String>,
    },
}

struct Tapped {
    mode: Tap,
    stats: Arc<Stats>,
    tx: Sender<Usage>,
    done: bool,
}

impl Tapped {
    fn push(&mut self, bytes: &[u8]) {
        match &mut self.mode {
            Tap::Off => {}
            Tap::Stream { split, acc } => {
                for v in split.push(bytes) {
                    acc.feed(&v);
                }
            }
            Tap::Buffer { buf, .. } => {
                if buf.len() + bytes.len() > MAX_BUFFERED_RESPONSE {
                    self.mode = Tap::Off;
                } else {
                    buf.extend_from_slice(bytes);
                }
            }
        }
    }

    fn finish(&mut self) {
        if self.done {
            return;
        }
        self.done = true;
        let usage = match std::mem::replace(&mut self.mode, Tap::Off) {
            Tap::Off => return,
            Tap::Stream { mut split, mut acc } => {
                if let Some(v) = split.finish() {
                    acc.feed(&v);
                }
                acc.finish()
            }
            Tap::Buffer {
                buf,
                provider,
                hint,
            } => match serde_json::from_slice::<Value>(&buf) {
                // Gemini's streamGenerateContent without alt=sse answers with a JSON array of chunks.
                Ok(Value::Array(items)) => {
                    let mut acc = StreamUsage::new(provider, hint.as_deref());
                    items.iter().for_each(|v| acc.feed(v));
                    acc.finish()
                }
                Ok(v) => extract(&v, Some(provider), hint.as_deref()),
                Err(_) => None,
            },
        };
        match usage {
            Some(u) => {
                self.stats.measured.fetch_add(1, Ordering::Relaxed);
                let _ = self.tx.send(u);
            }
            None => {
                self.stats.unmetered.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

impl Drop for Tapped {
    fn drop(&mut self) {
        self.finish();
    }
}
