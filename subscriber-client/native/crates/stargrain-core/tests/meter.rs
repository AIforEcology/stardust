//! The Meter and Core client against an in-memory stand-in for Stargrain Core.

use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::{json, Value};
use stargrain_core::adapters::Surface;
use stargrain_core::client::{HttpRequest, HttpResponse, HttpTransport};
use stargrain_core::context::fingerprint;
use stargrain_core::extract::{Provider, Usage};
use stargrain_core::meter::{Delivery, FixedClock, Meter, Observation, ObservedTurn};
use stargrain_core::outbox::Outbox;
use stargrain_core::settings;
use stargrain_core::store::MemoryStore;
use stargrain_core::tracker::TurnKind;

/// A tiny Core: registers installs, enriches events (stored once per event_id), sums them.
#[derive(Default)]
struct FakeCore {
    online: RefCell<bool>,
    /// Behaves like a Core older than spec v1.8, which rejects source_layer native_app.
    pre_v18: RefCell<bool>,
    keys: RefCell<HashMap<String, (String, bool)>>, // key -> (user_id, revoked)
    events: RefCell<Vec<Value>>,
    registrations: RefCell<u32>,
    /// The `client` each registration named, if any.
    clients: RefCell<Vec<Option<String>>>,
    log: RefCell<Vec<String>>,
}

impl FakeCore {
    fn new() -> Self {
        let c = Self::default();
        *c.online.borrow_mut() = true;
        c
    }
    fn respond(status: u16, body: Value) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status,
            body: serde_json::to_vec(&body).unwrap(),
        })
    }
    fn user_for(&self, req: &HttpRequest) -> Result<String, (u16, Value)> {
        let auth = req
            .headers
            .iter()
            .find(|(k, _)| k == "authorization")
            .map(|(_, v)| v.clone());
        let key = auth
            .and_then(|a| a.strip_prefix("Bearer ").map(str::to_owned))
            .ok_or((401, json!({"detail": "unauthorized"})))?;
        match self.keys.borrow().get(&key) {
            Some((_, true)) => Err((401, json!({"detail": "unauthorized", "key_revoked": true}))),
            Some((user, false)) => Ok(user.clone()),
            None => Err((401, json!({"detail": "unauthorized"}))),
        }
    }
}

impl HttpTransport for FakeCore {
    fn send(&self, req: HttpRequest) -> Result<HttpResponse, String> {
        self.log
            .borrow_mut()
            .push(format!("{} {}", req.method, req.url));
        if !*self.online.borrow() {
            return Err("connection refused".into());
        }
        let path = req.url.trim_start_matches("http://localhost:8080");
        match (req.method, path.split('?').next().unwrap()) {
            ("POST", "/v1/installs") => {
                let named = req
                    .body
                    .as_deref()
                    .and_then(|b| serde_json::from_slice::<Value>(b).ok())
                    .and_then(|v| v["client"].as_str().map(str::to_owned));
                self.clients.borrow_mut().push(named);
                let n = {
                    let mut r = self.registrations.borrow_mut();
                    *r += 1;
                    *r
                };
                let (key, user) = (format!("sk_{n}"), format!("user-{n}"));
                self.keys
                    .borrow_mut()
                    .insert(key.clone(), (user.clone(), false));
                Self::respond(
                    200,
                    json!({"key": key, "key_id": n, "user_id": user, "scopes": ["ingest.write", "reporting.read"]}),
                )
            }
            ("POST", "/v1/events") => {
                let user = match self.user_for(&req) {
                    Ok(u) => u,
                    Err((s, b)) => return Self::respond(s, b),
                };
                let mut ev: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                if *self.pre_v18.borrow() && ev["source_layer"] == "native_app" {
                    // What FastAPI answers for an enum value it doesn't know.
                    return Self::respond(
                        422,
                        json!({"detail": [{"type": "enum", "loc": ["body", "source_layer"], "msg": "Input should be 'chat_plugin', 'browser_ext' or 'infra_agent'"}]}),
                    );
                }
                if ev["tokens_in"].is_null() {
                    return Self::respond(422, json!({"detail": "invalid"}));
                }
                // As Core's auth.pin: a keyed event is recorded under the key's user; naming another is refused.
                if !ev["user_id"].is_null() && ev["user_id"] != user {
                    return Self::respond(
                        403,
                        json!({"detail": "this key can't write for another user"}),
                    );
                }
                ev["user_id"] = json!(user);
                if let Some(existing) = self
                    .events
                    .borrow()
                    .iter()
                    .find(|e| e["event_id"] == ev["event_id"])
                {
                    return Self::respond(200, existing.clone());
                }
                let tin = ev["tokens_in"].as_u64().unwrap() as f64;
                let tout = ev["tokens_out"].as_u64().unwrap() as f64;
                let enrich = json!({
                    "job_sji": "SJI-TEST", "cost_usd": (tin * 3.0 + tout * 15.0) / 1e6, "energy_wh": 0.001 * (tin + tout),
                    "grid_intensity_g_per_kwh": 400.0, "co2e_g": 0.0004 * (tin + tout), "water_ml": 0.002 * (tin + tout),
                    "confidence_tier": if ev["tokens_estimated"] == true { "estimated" } else { "measured" },
                    "indicator_code": "B2-M", "energy_source_code": "NGP", "grid_style": "grid-blend",
                    "grid_majority_share_pct": 42.6, "grid_diversified": false, "model_tier": "M", "methodology_version": "0.2",
                });
                for (k, v) in enrich.as_object().unwrap() {
                    ev[k] = v.clone();
                }
                self.events.borrow_mut().push(ev.clone());
                Self::respond(200, ev)
            }
            ("GET", "/v1/summary") => {
                let user = match self.user_for(&req) {
                    Ok(u) => u,
                    Err((s, b)) => return Self::respond(s, b),
                };
                let mine: Vec<Value> = self
                    .events
                    .borrow()
                    .iter()
                    .filter(|e| e["user_id"] == user)
                    .cloned()
                    .collect();
                let sum = |k: &str| {
                    mine.iter()
                        .map(|e| e[k].as_f64().unwrap_or(0.0))
                        .sum::<f64>()
                };
                let count = |k: &str| mine.iter().map(|e| e[k].as_u64().unwrap_or(0)).sum::<u64>();
                Self::respond(
                    200,
                    json!({
                        "events": mine.len(), "tokens_in": count("tokens_in"), "tokens_out": count("tokens_out"),
                        "cost_usd": sum("cost_usd"), "cost_unknown_events": 0, "energy_wh": sum("energy_wh"),
                        "co2e_g": sum("co2e_g"), "water_ml": sum("water_ml"), "indicator_code": if mine.is_empty() { Value::Null } else { json!("B2-M") },
                    }),
                )
            }
            _ => Self::respond(404, json!({"detail": "not found"})),
        }
    }
}

const CLOCK: FixedClock = FixedClock {
    unix_ms: 1_792_617_845_123,
    offset_minutes: -420,
};

fn turn(id: &str, kind: TurnKind, chars: u64) -> ObservedTurn {
    ObservedTurn {
        id: id.into(),
        kind,
        chars,
        streaming: false,
        fingerprint: fingerprint(&"x".repeat(chars as usize)),
        model_label: None,
    }
}

fn obs(turns: Vec<ObservedTurn>) -> Observation {
    Observation {
        app_id: "claude".into(),
        surface: Surface::Macos,
        conversation_key: "claude:conv-1".into(),
        turns,
        model_label: Some("Model: Opus 5.5 Medium".into()),
        hidden_chars_before: 0,
    }
}

fn sent(d: &Delivery) -> &stargrain_core::types::EnrichedEvent {
    match d {
        Delivery::Sent(e) => e,
        other => panic!("expected Sent, got {other:?}"),
    }
}

#[test]
fn test_sample_registers_once_and_reads_back_the_summary() {
    let (core, store) = (FakeCore::new(), MemoryStore::default());
    let mut m = Meter::new(&core, &store, &CLOCK);
    let e = sent(&m.send_test()).clone();
    assert_eq!(e.model, "claude-sonnet-5-5");
    assert_eq!((e.tokens_in, e.tokens_out), (Some(1000), Some(250)));
    assert_eq!(e.timestamp, "2026-10-21T14:24:05.123-07:00");
    assert_eq!(e.user_id.as_deref(), Some("user-1"));
    assert_eq!(m.badge().unwrap().text, "B2");
    assert_eq!(m.badge().unwrap().color, "#4AE87A");
    sent(&m.send_test());
    assert_eq!(
        *core.registrations.borrow(),
        1,
        "registers once, then reuses the key"
    );
    // After a restart (a new Meter), the badge comes back from the stored latest result.
    let m2 = Meter::new(&core, &store, &CLOCK);
    assert_eq!(m2.badge().unwrap().text, "B2");
    assert_eq!(m2.latest().last.unwrap().indicator_code, "B2-M");
    let s = m.client().summary().unwrap();
    assert_eq!(s.events, 2);
    assert_eq!(s.indicator_code.as_deref(), Some("B2-M"));
}

#[test]
fn native_capture_counts_new_replies_like_the_extension() {
    let (core, store) = (FakeCore::new(), MemoryStore::default());
    settings::set_enabled(&store, "claude", Surface::Macos, true).unwrap();
    let mut m = Meter::new(&core, &store, &CLOCK).allow_unverified(true);

    // History on screen at start is never counted.
    assert!(m
        .observe(&obs(vec![
            turn("u0", TurnKind::User, 400),
            turn("r0", TurnKind::Reply, 3600)
        ]))
        .is_empty());
    // The user sends a message; the reply streams, then settles.
    let base = [
        turn("u0", TurnKind::User, 400),
        turn("r0", TurnKind::Reply, 3600),
    ];
    let with = |extra: Vec<ObservedTurn>| obs(base.iter().cloned().chain(extra).collect());
    assert!(m
        .observe(&with(vec![turn("u1", TurnKind::User, 44)]))
        .is_empty());
    assert!(m
        .observe(&with(vec![
            turn("u1", TurnKind::User, 44),
            turn("r1", TurnKind::Reply, 500)
        ]))
        .is_empty());
    let mut out = Vec::new();
    for _ in 0..3 {
        out.extend(m.observe(&with(vec![
            turn("u1", TurnKind::User, 44),
            turn("r1", TurnKind::Reply, 3792),
        ])));
    }
    assert_eq!(out.len(), 1);
    let e = sent(&out[0]);
    // No running total yet: input = rendered context before the message (400 + 3600) + 44.
    assert_eq!(e.tokens_in, Some(4044_u64.div_ceil(4)));
    assert_eq!(e.tokens_out, Some(948));
    assert!(e.tokens_estimated);
    assert_eq!(e.model, "claude-opus-5-5");
    assert_eq!(e.provider, "anthropic");
    assert_eq!(serde_json::to_value(e.source_layer).unwrap(), "native_app");
    let status = m.status("claude", Surface::Macos);
    assert_eq!(status.replies_sent, 1);
    assert_eq!(
        status.line("Claude"),
        "Measuring Claude: 1 new reply sent since it opened."
    );
    assert!(m.last("claude", Surface::Macos).last.is_some());

    // The reply unmounts and remounts with a new element ID: recognized by its fingerprint.
    let remount = ObservedTurn {
        id: "r1-again".into(),
        ..turn("r1", TurnKind::Reply, 3792)
    };
    for _ in 0..3 {
        assert!(m
            .observe(&with(vec![turn("u1", TurnKind::User, 44), remount.clone()]))
            .is_empty());
    }
}

#[test]
fn nothing_is_measured_without_opt_in_or_on_unverified_surfaces() {
    let (core, store) = (FakeCore::new(), MemoryStore::default());
    let mut m = Meter::new(&core, &store, &CLOCK);
    let live = |m: &mut Meter| {
        let mut out = Vec::new();
        out.extend(m.observe(&obs(vec![])));
        out.extend(m.observe(&obs(vec![turn("u1", TurnKind::User, 10)])));
        for _ in 0..3 {
            out.extend(m.observe(&obs(vec![
                turn("u1", TurnKind::User, 10),
                turn("r1", TurnKind::Reply, 99),
            ])));
        }
        out
    };
    assert!(live(&mut m).is_empty(), "off by default");
    assert_eq!(
        m.status("claude", Surface::Macos).line("Claude"),
        "Measure is off for Claude."
    );

    settings::set_enabled(&store, "claude", Surface::Macos, true).unwrap();
    assert!(
        live(&mut m).is_empty(),
        "the macOS adapter isn't verified on the live app yet"
    );
    assert!(m
        .status("claude", Surface::Macos)
        .problem
        .unwrap()
        .contains("hasn't been checked"));
    assert!(core.events.borrow().is_empty());
}

#[test]
fn offline_events_wait_with_their_time_of_use_and_are_sent_once() {
    let (core, store) = (FakeCore::new(), MemoryStore::default());
    let mut m = Meter::new(&core, &store, &CLOCK);
    sent(&m.send_test()); // registers while online
    *core.online.borrow_mut() = false;
    let usage = Usage {
        provider: Provider::Openai,
        model: "gpt-5.6".into(),
        tokens_in: 100,
        tokens_out: 20,
        tokens_cached_in: None,
    };
    assert!(matches!(m.record_measured(&usage), Delivery::Queued { .. }));
    assert!(matches!(m.record_measured(&usage), Delivery::Queued { .. }));
    assert_eq!(Outbox::new(&store).pending().len(), 2);
    // Each Core has its own outbox: another Core never receives these.
    settings::set_api_base(&store, "http://127.0.0.1:9999").unwrap();
    assert!(Outbox::new(&store).pending().is_empty());
    settings::set_api_base(&store, "http://localhost:8080").unwrap();
    assert_eq!(m.badge().unwrap().text, "!");

    // Core is reset while we're offline: the queued events must still be accepted, under the new ID.
    core.keys.borrow_mut().clear();
    *core.online.borrow_mut() = true;
    let report = m.flush();
    assert_eq!((report.sent.len(), report.remaining), (2, 0));
    assert!(report
        .sent
        .iter()
        .all(|e| e.user_id.as_deref() == Some("user-2")));
    assert!(report
        .sent
        .iter()
        .all(|e| !e.tokens_estimated && e.timestamp == "2026-10-21T14:24:05.123-07:00"));
    assert_eq!(
        serde_json::to_value(report.sent[0].source_layer).unwrap(),
        "infra_agent"
    );
    // A resend of an accepted event (answer lost) is stored once by Core.
    assert_eq!(core.events.borrow().len(), 3);
}

#[test]
fn unknown_key_re_registers_once_but_revoked_key_stays_revoked() {
    let (core, store) = (FakeCore::new(), MemoryStore::default());
    let mut m = Meter::new(&core, &store, &CLOCK);
    sent(&m.send_test());
    // Core was reset: it no longer knows the key. The client registers again and carries on.
    core.keys.borrow_mut().clear();
    let e = sent(&m.send_test()).clone();
    assert_eq!(e.user_id.as_deref(), Some("user-2"));
    assert_eq!(*core.registrations.borrow(), 2);

    // The operator revokes the key: stop, keep the event, never re-register.
    core.keys.borrow_mut().get_mut("sk_2").unwrap().1 = true;
    match m.send_test() {
        Delivery::Queued { reason, .. } => assert!(reason.contains("revoked"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        *core.registrations.borrow(),
        2,
        "a revoked install never registers again"
    );
    assert!(m
        .client()
        .summary()
        .unwrap_err()
        .to_string()
        .contains("revoked"));
}

#[test]
fn an_event_core_refuses_is_dropped_so_it_cant_block_the_outbox() {
    let (core, store) = (FakeCore::new(), MemoryStore::default());
    let mut m = Meter::new(&core, &store, &CLOCK);
    sent(&m.send_test());
    let mut bad = Outbox::new(&store).pending();
    assert!(bad.is_empty());
    bad.push(serde_json::from_value(json!({
        "event_id": "bad-1", "source_layer": "infra_agent", "provider": "openai", "model": "x",
        "timestamp": "2026-10-21T14:24:05.123-07:00", "tokens_in": null, "tokens_out": 1, "user_id": "user-1"
    })).unwrap());
    Outbox::new(&store).replace(&bad).unwrap();
    let report = m.flush();
    assert_eq!((report.rejected, report.remaining), (1, 0));
    sent(&m.send_test());
}

#[test]
fn a_core_without_self_registration_uses_the_local_id() {
    struct LocalCore(FakeCore);
    impl HttpTransport for LocalCore {
        fn send(&self, req: HttpRequest) -> Result<HttpResponse, String> {
            if req.url.ends_with("/v1/installs") {
                return Ok(HttpResponse {
                    status: 404,
                    body: b"{}".to_vec(),
                });
            }
            // Accept events without a key, as a local Core does.
            let mut req = req;
            req.headers
                .push(("authorization".into(), "Bearer local".into()));
            self.0
                .keys
                .borrow_mut()
                .entry("local".into())
                .or_insert((String::new(), false));
            let body: Value = req
                .body
                .as_deref()
                .map(|b| serde_json::from_slice(b).unwrap())
                .unwrap_or(Value::Null);
            if let Some(u) = body["user_id"].as_str() {
                self.0
                    .keys
                    .borrow_mut()
                    .insert("local".into(), (u.to_owned(), false));
            }
            self.0.send(req)
        }
    }
    let (core, store) = (LocalCore(FakeCore::new()), MemoryStore::default());
    let mut m = Meter::new(&core, &store, &CLOCK);
    let e = sent(&m.send_test()).clone();
    let local = settings::load(&store).unwrap().user_id;
    assert_eq!(e.user_id.as_deref(), Some(local.as_str()));
}

#[test]
fn registration_says_which_client_it_is() {
    let (core, store) = (FakeCore::new(), MemoryStore::default());
    sent(
        &Meter::new(&core, &store, &CLOCK)
            .client_kind("desktop")
            .send_test(),
    );
    let (core2, store2) = (FakeCore::new(), MemoryStore::default());
    sent(&Meter::new(&core2, &store2, &CLOCK).send_test());
    assert_eq!(*core.clients.borrow(), vec![Some("desktop".to_owned())]);
    assert_eq!(
        *core2.clients.borrow(),
        vec![None],
        "no client named: no body, as the extension does"
    );
}

#[test]
fn an_older_core_gets_native_captures_as_chat_plugin() {
    let (core, store) = (FakeCore::new(), MemoryStore::default());
    *core.pre_v18.borrow_mut() = true;
    let mut m = Meter::new(&core, &store, &CLOCK);
    let e = sent(&m.record_shared("claude", 4000, 1200, Some("Model: Opus 5.5"))).clone();
    assert_eq!(serde_json::to_value(e.source_layer).unwrap(), "chat_plugin");
    assert_eq!(e.model, "claude-opus-5-5");
    // A current Core keeps native_app.
    *core.pre_v18.borrow_mut() = false;
    let e = sent(&m.record_shared("claude", 10, 10, None)).clone();
    assert_eq!(serde_json::to_value(e.source_layer).unwrap(), "native_app");
    // Measured usage is infra_agent and never needs the fallback.
    *core.pre_v18.borrow_mut() = true;
    let u = Usage {
        provider: Provider::Anthropic,
        model: "claude-haiku-4-5".into(),
        tokens_in: 5,
        tokens_out: 6,
        tokens_cached_in: None,
    };
    assert_eq!(
        serde_json::to_value(sent(&m.record_measured(&u)).source_layer).unwrap(),
        "infra_agent"
    );
}
