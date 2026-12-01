//! The gateway end to end: a fake upstream API, the gateway in front of it, an HTTP client.

use std::io::{Read, Write};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use stargrain_core::extract::{Provider, Usage};
use stargrain_gateway::{Config, Gateway, Route};

const SSE_HEAD: &str = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-sonnet-5-5\",\"usage\":{\"input_tokens\":25,\"cache_read_input_tokens\":100,\"output_tokens\":1}}}\n\n";
const SSE_TAIL: &str = "event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":15}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

/// A fake AI API. Streams SSE with a pause in the middle, so streaming can be checked.
fn fake_upstream() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for mut req in server.incoming_requests() {
            std::thread::spawn(move || {
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                let url = req.url().to_owned();
                let auth = req
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("x-api-key"))
                    .map(|h| h.value.to_string());
                let json_resp = |status: u16, v: Value| {
                    tiny_http::Response::from_string(v.to_string())
                        .with_status_code(status)
                        .with_header(
                            tiny_http::Header::from_bytes("content-type", "application/json")
                                .unwrap(),
                        )
                };
                match url.as_str() {
                    "/v1/messages" if body.contains("\"stream\":true") => {
                        assert_eq!(auth.as_deref(), Some("sk-test"), "API key passed through");
                        let mut w = req.into_writer();
                        let send = |w: &mut Box<dyn Write + Send>, s: &str| {
                            write!(w, "{:x}\r\n{s}\r\n", s.len()).unwrap();
                            w.flush().unwrap();
                        };
                        write!(w, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n").unwrap();
                        send(&mut w, SSE_HEAD);
                        std::thread::sleep(Duration::from_millis(800));
                        send(&mut w, SSE_TAIL);
                        write!(w, "0\r\n\r\n").unwrap();
                        w.flush().unwrap();
                    }
                    "/v1/messages" => {
                        let _ = req.respond(json_resp(200, json!({"type": "message", "model": "claude-haiku-4-5", "usage": {"input_tokens": 8, "output_tokens": 9}})));
                    }
                    "/v1/chat/completions" => {
                        let _ = req.respond(json_resp(200, json!({"object": "chat.completion", "model": "gpt-5.6", "usage": {"prompt_tokens": 100, "completion_tokens": 20}})));
                    }
                    "/v1beta/models/gemini-3-pro:streamGenerateContent" => {
                        let _ = req.respond(json_resp(200, json!([
                            {"usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 2}},
                            {"usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 30}}
                        ])));
                    }
                    "/v1/models" => {
                        let _ = req.respond(json_resp(
                            200,
                            json!({"data": [{"id": "claude-sonnet-5-5"}]}),
                        ));
                    }
                    _ => {
                        let _ = req.respond(json_resp(
                            429,
                            json!({"error": "rate limited", "usage": {"input_tokens": 1}}),
                        ));
                    }
                }
            });
        }
    });
    base
}

struct Setup {
    gw: Gateway,
    rx: Receiver<Usage>,
    base: String,
}

fn setup() -> Setup {
    let upstream = fake_upstream();
    let routes = vec![
        Route {
            prefix: "anthropic".into(),
            provider: Provider::Anthropic,
            upstream: upstream.clone(),
        },
        Route {
            prefix: "openai".into(),
            provider: Provider::Openai,
            upstream: upstream.clone(),
        },
        Route {
            prefix: "gemini".into(),
            provider: Provider::Google,
            upstream,
        },
    ];
    let (tx, rx) = channel();
    let (gw, serve) = Gateway::bind(
        Config {
            port: 0,
            routes,
            otlp_token: Some("tok".into()),
        },
        tx,
    )
    .unwrap();
    std::thread::spawn(serve);
    let base = format!("http://127.0.0.1:{}", gw.port);
    Setup { gw, rx, base }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

fn usage(rx: &Receiver<Usage>) -> Usage {
    rx.recv_timeout(Duration::from_secs(5))
        .expect("usage recorded")
}

#[test]
fn non_streaming_responses_pass_through_and_are_measured() {
    let s = setup();
    let a = agent();
    let mut r = a
        .post(format!("{}/anthropic/v1/messages", s.base))
        .header("x-api-key", "sk-test")
        .send(r#"{"model":"claude-haiku-4-5"}"#)
        .unwrap();
    assert_eq!(r.status(), 200);
    let body: Value = serde_json::from_slice(&r.body_mut().read_to_vec().unwrap()).unwrap();
    assert_eq!(body["model"], "claude-haiku-4-5");
    let u = usage(&s.rx);
    assert_eq!(
        (u.provider, u.tokens_in, u.tokens_out),
        (Provider::Anthropic, 8, 9)
    );

    a.post(format!("{}/openai/v1/chat/completions", s.base))
        .send("{}")
        .unwrap();
    let u = usage(&s.rx);
    assert_eq!(
        (u.provider, u.model.as_str(), u.tokens_in, u.tokens_out),
        (Provider::Openai, "gpt-5.6", 100, 20)
    );

    // Gemini: model from the path, usage from the last chunk of the JSON array.
    a.post(format!(
        "{}/gemini/v1beta/models/gemini-3-pro:streamGenerateContent",
        s.base
    ))
    .send("{}")
    .unwrap();
    let u = usage(&s.rx);
    assert_eq!(
        (u.provider, u.model.as_str(), u.tokens_in, u.tokens_out),
        (Provider::Google, "gemini-3-pro", 10, 30)
    );
}

#[test]
fn streams_arrive_as_they_are_produced_and_are_measured() {
    let s = setup();
    let start = Instant::now();
    let mut r = agent()
        .post(format!("{}/anthropic/v1/messages", s.base))
        .header("x-api-key", "sk-test")
        .send(r#"{"model":"claude-sonnet-5-5","stream":true}"#)
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers().get("content-type").unwrap(),
        "text/event-stream"
    );
    let mut reader = r.body_mut().as_reader();
    let mut first = vec![0u8; SSE_HEAD.len()];
    reader.read_exact(&mut first).unwrap();
    let first_at = start.elapsed();
    assert!(
        first_at < Duration::from_millis(600),
        "first event took {first_at:?}: the gateway buffered the stream"
    );
    let mut rest = String::new();
    reader.read_to_string(&mut rest).unwrap();
    assert_eq!(
        String::from_utf8(first).unwrap() + &rest,
        format!("{SSE_HEAD}{SSE_TAIL}"),
        "byte for byte"
    );
    let u = usage(&s.rx);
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
fn errors_and_responses_without_usage_record_nothing() {
    let s = setup();
    let a = agent();
    let r = a
        .post(format!("{}/anthropic/v1/other", s.base))
        .send("{}")
        .unwrap();
    assert_eq!(r.status(), 429, "upstream status passes through");
    let r = a
        .get(format!("{}/anthropic/v1/models", s.base))
        .call()
        .unwrap();
    assert_eq!(r.status(), 200);
    assert!(s.rx.recv_timeout(Duration::from_millis(500)).is_err());
    let h: Value = serde_json::from_slice(
        &a.get(format!("{}/healthz", s.base))
            .call()
            .unwrap()
            .body_mut()
            .read_to_vec()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        h["unmetered"], 1,
        "the model list carried no usage; the error isn't counted"
    );
}

#[test]
fn web_pages_and_foreign_hosts_are_refused() {
    let s = setup();
    let a = agent();
    let r = a
        .post(format!("{}/anthropic/v1/messages", s.base))
        .header("origin", "https://evil.example")
        .send("{}")
        .unwrap();
    assert_eq!(r.status(), 403);
    let r = a
        .post(format!("{}/anthropic/v1/messages", s.base))
        .header("host", "evil.example")
        .send("{}")
        .unwrap();
    assert_eq!(r.status(), 403);
    let r = a.get(format!("{}/nowhere", s.base)).call().unwrap();
    assert_eq!(r.status(), 404);
    assert_eq!(s.gw.health()["refused"], 2);
}

#[test]
fn otlp_logs_need_the_token_and_a_known_encoding() {
    let s = setup();
    let a = agent();
    let doc = json!({"resourceLogs": [{"scopeLogs": [{"logRecords": [{"attributes": [
        {"key": "event.name", "value": {"stringValue": "api_request"}},
        {"key": "model", "value": {"stringValue": "claude-opus-5-5"}},
        {"key": "input_tokens", "value": {"intValue": "40"}},
        {"key": "output_tokens", "value": {"intValue": "60"}},
    ]}]}]}]});
    let url = format!("{}/v1/logs", s.base);
    assert_eq!(
        a.post(&url)
            .header("content-type", "application/json")
            .send(doc.to_string())
            .unwrap()
            .status(),
        401
    );
    let r = a
        .post(&url)
        .header("authorization", "Bearer tok")
        .header("content-type", "text/plain")
        .send("x")
        .unwrap();
    assert_eq!(r.status(), 415);
    let r = a
        .post(&url)
        .header("authorization", "Bearer tok")
        .header("content-type", "application/x-protobuf")
        .send(&b"\x0a\x05"[..])
        .unwrap();
    assert_eq!(r.status(), 400, "truncated protobuf");
    let r = a
        .post(&url)
        .header("authorization", "Bearer tok")
        .header("content-type", "application/json")
        .send(doc.to_string())
        .unwrap();
    assert_eq!(r.status(), 200);
    let u = usage(&s.rx);
    assert_eq!(
        (u.model.as_str(), u.tokens_in, u.tokens_out),
        ("claude-opus-5-5", 40, 60)
    );
}

/// What the fixture (tests/data/make_otlp_fixture.py) holds: Claude Code twice, Gemini CLI and Codex CLI.
fn fixture_usage() -> Vec<(Provider, &'static str, u64, u64, Option<u64>)> {
    vec![
        (
            Provider::Anthropic,
            "claude-sonnet-5-5",
            1062,
            300,
            Some(1000),
        ),
        (Provider::Anthropic, "claude-opus-5-5", 7, 9, None),
        (Provider::Google, "gemini-3-pro", 35, 140, Some(10)),
        (Provider::Openai, "gpt-5.6-codex", 500, 120, Some(200)),
    ]
}

fn post_fixture(
    s: &Setup,
    ctype: &str,
    body: Vec<u8>,
    gzip: bool,
) -> Vec<(Provider, String, u64, u64, Option<u64>)> {
    let mut req = agent()
        .post(format!("{}/v1/logs", s.base))
        .header("authorization", "Bearer tok")
        .header("content-type", ctype);
    let body = if gzip {
        req = req.header("content-encoding", "gzip");
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(&body).unwrap();
        e.finish().unwrap()
    } else {
        body
    };
    let mut r = req.send(&body[..]).unwrap();
    assert_eq!(r.status(), 200);
    let answer = r.body_mut().read_to_vec().unwrap();
    if ctype.contains("protobuf") {
        assert!(answer.is_empty(), "an empty ExportLogsServiceResponse");
        assert_eq!(
            r.headers().get("content-type").unwrap(),
            "application/x-protobuf"
        );
    }
    (0..4)
        .map(|_| usage(&s.rx))
        .map(|u| {
            (
                u.provider,
                u.model,
                u.tokens_in,
                u.tokens_out,
                u.tokens_cached_in,
            )
        })
        .collect()
}

#[test]
fn claude_code_codex_and_gemini_telemetry_in_protobuf_json_and_gzip() {
    let s = setup();
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let pb = std::fs::read(data.join("otlp-logs.pb")).unwrap();
    let js = std::fs::read(data.join("otlp-logs.json")).unwrap();
    let want: Vec<_> = fixture_usage()
        .into_iter()
        .map(|(p, m, i, o, c)| (p, m.to_owned(), i, o, c))
        .collect();
    assert_eq!(
        post_fixture(&s, "application/x-protobuf", pb.clone(), false),
        want,
        "protobuf"
    );
    assert_eq!(
        post_fixture(&s, "application/json", js, false),
        want,
        "JSON"
    );
    assert_eq!(
        post_fixture(&s, "application/x-protobuf", pb, true),
        want,
        "gzip"
    );
    // Nothing else in the fixture (tool results, request events, deltas, failed completions) counted.
    assert!(s.rx.recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(s.gw.health()["otlp_records"], 12);
}
