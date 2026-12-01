//! `stargrain`: a diagnostic CLI on the shared core (native-clients.md §10). It exercises the same
//! code paths the desktop and mobile shells will use, against any Stargrain Core.

use std::io::Read;
use std::process::ExitCode;

use serde_json::{json, Value};
use stargrain_core::adapters::{apps, Surface};
use stargrain_core::extract::{extract, Provider, Usage};
use stargrain_core::format::{event_more, event_rows, rows_to_text, summary_more, summary_rows};
use stargrain_core::meter::{Delivery, Meter};
use stargrain_core::outbox::Outbox;
use stargrain_core::settings;
use stargrain_core::store::FileStore;
use stargrain_platform::{state_path, LocalClock, UreqTransport};

const USAGE: &str = "\
stargrain: Stargrain native client tools (diagnostics)

Usage: stargrain [--json] <command> [args]

Commands:
  status                         Core address and health, install ID, opt-ins, outbox
  core <url>                     Use another Core (https, or http for localhost)
  test                           Send the Test sample (Claude Sonnet 5.5, 1,000 in / 250 out)
  summary                        Your totals and overall indicator code
  record <provider> <model> <tokens-in> <tokens-out>
                                 Record measured usage (provider: anthropic, openai, google, ollama)
  extract [file]                 Record usage from a provider API response (JSON file, or stdin)
  flush                          Send events waiting in the outbox
  gateway [--port N]             Run the local gateway: measured API usage, and Claude Code, Codex and Gemini CLI telemetry
  connect [--port N]             Point installed coding tools' telemetry at the gateway (the desktop app does this itself)
  disconnect [--port N]          Remove what connect wrote
  apps                           AI-company adapters and where each is verified
  enable <app> <surface>         Switch measuring on for an app surface (e.g. claude macos)
  disable <app> <surface>        Switch it off

State is kept in $STARGRAIN_HOME/state.json (default: the platform's app-data folder).";

struct Out {
    json: bool,
}

impl Out {
    fn show(&self, value: Value, text: impl FnOnce() -> String) {
        if self.json {
            println!("{}", serde_json::to_string_pretty(&value).expect("JSON"));
        } else {
            print!("{}", text());
        }
    }
}

fn delivery(out: &Out, d: Delivery) -> Result<(), String> {
    match d {
        Delivery::Sent(e) => {
            let value = serde_json::to_value(&*e).expect("event serializes");
            out.show(value, || {
                format!(
                    "{}  (event {})\n{}",
                    e.indicator_code,
                    e.event_id,
                    rows_to_text(&[event_rows(&e), event_more(&e)].concat())
                )
            });
            Ok(())
        }
        Delivery::Queued { event_id, reason } => {
            out.show(json!({"queued": event_id, "reason": reason}), || {
                format!("Queued {event_id}: {reason}\nIt will be sent by `stargrain flush` or the next event.\n")
            });
            Err("not sent yet".into())
        }
        Delivery::Skipped(reason) => Err(reason),
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let json = args.iter().any(|a| a == "--json");
    let args: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--json")
        .collect();
    let out = Out { json };
    let Some((&cmd, rest)) = args.split_first() else {
        println!("{USAGE}");
        return Ok(());
    };

    let store = FileStore::open(state_path()).map_err(|e| e.to_string())?;
    let transport = UreqTransport::new(concat!("stargrain-cli/", env!("CARGO_PKG_VERSION")));
    let clock = LocalClock;
    let mut meter = Meter::new(&transport, &store, &clock).client_kind("cli");
    let surface = |s: &str| {
        Surface::parse(s).ok_or_else(|| {
            format!("unknown surface {s:?} (web, macos, windows, linux, android, ios, api)")
        })
    };

    match (cmd, rest) {
        ("help" | "-h" | "--help", _) => println!("{USAGE}"),
        ("status", []) => {
            let s = settings::load(&store).map_err(|e| e.to_string())?;
            let client = meter.client();
            let health = client.health().map_err(|e| e.to_string());
            let user = client.current_user_id().map_err(|e| e.to_string());
            let outbox = Outbox::new(&store);
            let value = json!({
                "state": store.path(), "core": s.api_base, "core_ok": health.as_ref().ok().and_then(|h| h.get("ok").cloned()),
                "core_error": health.as_ref().err(), "install_id": user.as_ref().ok(), "enabled": s.enabled,
                "outbox": outbox.pending().len(), "outbox_dropped": outbox.dropped(),
            });
            out.show(value, || {
                format!(
                    "State:       {}\nCore:        {} ({})\nInstall ID:  {}\nMeasuring:   {}\nOutbox:      {} waiting{}\n",
                    store.path().display(),
                    s.api_base,
                    match &health {
                        Ok(h) if h.get("ok") == Some(&json!(true)) => "ok".to_owned(),
                        Ok(_) => "not ok".to_owned(),
                        Err(e) => e.clone(),
                    },
                    user.unwrap_or_else(|e| format!("unknown ({e})")),
                    if s.enabled.is_empty() { "nothing (off by default)".to_owned() } else { s.enabled.join(", ") },
                    outbox.pending().len(),
                    match outbox.dropped() {
                        0 => String::new(),
                        n => format!(", {n} dropped while full"),
                    },
                )
            });
        }
        ("core", [url]) => {
            let base = settings::set_api_base(&store, url).map_err(|e| e.to_string())?;
            out.show(json!({"core": base}), || {
                format!("Core set to {base}. Keys are kept per Core.\n")
            });
        }
        ("test", []) => delivery(&out, meter.send_test())?,
        ("summary", []) => {
            let s = meter.client().summary().map_err(|e| e.to_string())?;
            out.show(serde_json::to_value(&s).expect("summary"), || {
                format!(
                    "Your total\n{}",
                    rows_to_text(&[summary_rows(&s), summary_more(&s)].concat())
                )
            });
        }
        ("record", [provider, model, tin, tout]) => {
            let provider = Provider::parse(provider)
                .ok_or_else(|| format!("unknown provider {provider:?}"))?;
            let n = |s: &str| {
                s.parse::<u64>()
                    .map_err(|_| format!("{s:?} isn't a token count"))
            };
            let usage = Usage {
                provider,
                model: (*model).into(),
                tokens_in: n(tin)?,
                tokens_out: n(tout)?,
                tokens_cached_in: None,
            };
            delivery(&out, meter.record_measured(&usage))?;
        }
        ("extract", rest) if rest.len() <= 1 => {
            let mut raw = String::new();
            match rest.first() {
                Some(path) if *path != "-" => {
                    raw = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?
                }
                _ => {
                    std::io::stdin()
                        .read_to_string(&mut raw)
                        .map_err(|e| e.to_string())?;
                }
            }
            let response: Value =
                serde_json::from_str(&raw).map_err(|e| format!("not JSON: {e}"))?;
            let usage =
                extract(&response, None, None).ok_or("no token usage found in that response")?;
            delivery(&out, meter.record_measured(&usage))?;
        }
        ("gateway", rest) => run_gateway(&out, &store, &transport, &clock, rest)?,
        (cmd @ ("connect" | "disconnect"), rest) => {
            connect_tools(&out, &store, cmd == "connect", rest)?
        }
        ("flush", []) => {
            let r = meter.flush();
            out.show(json!({"sent": r.sent.len(), "rejected": r.rejected, "remaining": r.remaining, "error": r.error}), || {
                format!(
                    "Sent {}, rejected {}, waiting {}{}\n",
                    r.sent.len(),
                    r.rejected,
                    r.remaining,
                    r.error.as_ref().map(|e| format!(" ({e})")).unwrap_or_default()
                )
            });
        }
        ("apps", []) => {
            let value: Vec<Value> = apps()
                .iter()
                .map(|a| {
                    json!({
                        "id": a.id, "name": a.name, "company": a.company, "provider": a.provider, "status": a.status,
                        "surfaces": a.surfaces.iter().map(|(k, s)| (k.clone(), json!(s.verified))).collect::<serde_json::Map<_, _>>(),
                        "api": a.api.as_ref().map(|x| x.format.clone()),
                    })
                })
                .collect();
            out.show(Value::Array(value), || {
                let mut t = String::new();
                for a in apps() {
                    let surfaces: Vec<String> = a
                        .surfaces
                        .iter()
                        .map(|(k, s)| format!("{k}{}", if s.verified.is_some() { " ✓" } else { "" }))
                        .collect();
                    t.push_str(&format!(
                        "{:<11} {:<12} {:<8} {}{}\n",
                        a.id,
                        a.company,
                        a.status.as_deref().unwrap_or(""),
                        surfaces.join(", "),
                        a.api.as_ref().map(|x| format!(" · api: {}", x.format)).unwrap_or_default()
                    ));
                }
                t.push_str("✓ = verified on the live app. Native capture runs only on verified surfaces.\n");
                t
            });
        }
        ("enable" | "disable", [app, surf]) => {
            let surf = surface(surf)?;
            if stargrain_core::adapters::app_by_id(app).is_none() {
                return Err(format!("no adapter {app:?}; see `stargrain apps`"));
            }
            settings::set_enabled(&store, app, surf, cmd == "enable").map_err(|e| e.to_string())?;
            out.show(
                json!({"app": app, "surface": surf, "enabled": cmd == "enable"}),
                || {
                    format!(
                        "Measuring {app} on {}: {}\n",
                        surf.as_str(),
                        if cmd == "enable" { "on" } else { "off" }
                    )
                },
            );
        }
        _ => {
            return Err(format!(
                "unknown command or arguments: {}\n\n{USAGE}",
                args.join(" ")
            ))
        }
    }
    Ok(())
}

/// Connect or disconnect the coding tools found in the home folder (native-clients.md §4.4).
fn connect_tools(out: &Out, store: &FileStore, on: bool, rest: &[&str]) -> Result<(), String> {
    use stargrain_core::store::{get_as, set_as};
    use stargrain_gateway::connect::{self, Tool};
    use stargrain_gateway::{new_token, DEFAULT_PORT};

    let port: u16 = match rest {
        [] => DEFAULT_PORT,
        ["--port", p] => p.parse().map_err(|_| format!("{p:?} isn't a port"))?,
        _ => return Err("usage: stargrain connect|disconnect [--port N]".into()),
    };
    let home = connect::home_dir().ok_or("can't find the home folder")?;
    let base = format!("http://127.0.0.1:{port}");
    let token = match get_as::<String>(store, "gateway_token") {
        Some(t) => t,
        None => {
            let t = new_token();
            set_as(store, "gateway_token", &t).map_err(|e| e.to_string())?;
            t
        }
    };
    let mut list = Vec::new();
    for t in Tool::ALL {
        let s = if on {
            connect::connect(t, &home, &base, &token)
        } else {
            connect::disconnect(t, &home, &base)
        }
        .map_err(|e| format!("{}: {e}", t.name()))?;
        list.push(s);
    }
    out.show(json!(list), || {
        list.iter()
            .map(|s| {
                let v = serde_json::to_value(&s.state).unwrap_or_default();
                format!("{:<12} {}\n", s.name, v["state"].as_str().unwrap_or("?"))
            })
            .collect()
    });
    Ok(())
}

/// Run the gateway in the foreground until interrupted, recording measured usage through the core.
fn run_gateway(
    out: &Out,
    store: &FileStore,
    transport: &UreqTransport,
    clock: &LocalClock,
    rest: &[&str],
) -> Result<(), String> {
    use stargrain_core::store::{get_as, set_as};
    use stargrain_gateway::{
        default_routes, new_token, run_recorder, Config, Gateway, DEFAULT_PORT,
    };

    let port = match rest {
        [] => DEFAULT_PORT,
        ["--port", p] => p.parse().map_err(|_| format!("{p:?} isn't a port"))?,
        _ => return Err("usage: stargrain gateway [--port N]".into()),
    };
    // The OTLP receiver's token is made once and kept, so tools stay configured across restarts.
    let token = match get_as::<String>(store, "gateway_token") {
        Some(t) => t,
        None => {
            let t = new_token();
            set_as(store, "gateway_token", &t).map_err(|e| e.to_string())?;
            t
        }
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let (gw, serve) = Gateway::bind(
        Config {
            port,
            routes: default_routes(),
            otlp_token: Some(token.clone()),
        },
        tx,
    )
    .map_err(|e| format!("can't listen on 127.0.0.1:{port}: {e}"))?;
    let base = format!("http://127.0.0.1:{}", gw.port);
    let guide = stargrain_gateway::setup(&base, &token);
    let mut text = format!(
        "Stargrain gateway on {base} (Ctrl-C to stop). Recording to {}\n",
        store.path().display()
    );
    text.push_str("Point an app or tool at it to measure its usage. API keys pass through; nothing you write is stored.\n");
    for s in &guide {
        text.push_str(&format!("\n{} ({}):\n", s.name, s.place));
        for line in s.settings.lines() {
            text.push_str(&format!("  {line}\n"));
        }
        if let Some(n) = s.note {
            text.push_str(&format!("  ({n})\n"));
        }
    }
    text.push('\n');
    out.show(
        serde_json::json!({"listening": base, "setup": guide}),
        || text,
    );
    std::thread::spawn(serve);

    let meter = std::cell::RefCell::new(Meter::new(transport, store, clock).client_kind("cli"));
    run_recorder(
        rx,
        |usage| {
            let line = match meter.borrow_mut().record_measured(&usage) {
                Delivery::Sent(e) => format!(
                    "{} {} {}/{} → {}",
                    usage.provider.slug(),
                    usage.model,
                    usage.tokens_in,
                    usage.tokens_out,
                    e.indicator_code
                ),
                Delivery::Queued { reason, .. } => {
                    format!("{} {} queued: {reason}", usage.provider.slug(), usage.model)
                }
                Delivery::Skipped(reason) => format!(
                    "{} {} not recorded: {reason}",
                    usage.provider.slug(),
                    usage.model
                ),
            };
            eprintln!("{line}");
        },
        || {
            let r = meter.borrow_mut().flush();
            if !r.sent.is_empty() {
                eprintln!("sent {} queued events", r.sent.len());
            }
        },
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stargrain: {e}");
            ExitCode::FAILURE
        }
    }
}
