//! The core thread: the only owner of the Meter, the state file and the Core connection.
//! The panel, the tray and the gateway talk to it by message, so state is written from one place.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use serde_json::{json, Value};
use stargrain_core::extract::Usage;
use stargrain_core::format::{event_more, event_rows, summary_more, summary_rows};
use stargrain_core::meter::{Delivery, Meter};
use stargrain_core::outbox::Outbox;
use stargrain_core::settings;
use stargrain_core::store::{get_as, set_as, FileStore, KeyValueStore};
use stargrain_platform::{LocalClock, UreqTransport};

pub type Reply<T> = Sender<T>;

pub enum Msg {
    /// Measured usage from the gateway.
    Usage(Usage),
    Test(Reply<Value>),
    Panel(Reply<Value>),
    Summary(Reply<Value>),
    SetCore(String, Reply<Result<String, String>>),
    /// (enabled, OTLP token): read, creating the token on first use.
    GatewayConfig(Reply<(bool, String)>),
    SetGatewayEnabled(bool),
    /// Coding tools the user switched off in the panel (ids from `connect::Tool::id`).
    ToolsOff(Reply<Vec<String>>),
    SetToolOff(String, bool),
    /// True the first time it's asked on this install (for one-time setup such as launch at login).
    FirstRun(&'static str, Reply<bool>),
}

/// What the core thread tells the app after something changed: the badge to show.
pub type OnChange = Box<dyn Fn(Option<(String, String)>) + Send>;

const GATEWAY_ENABLED: &str = "gateway_enabled";
const GATEWAY_TOKEN: &str = "gateway_token";
const TOOLS_OFF: &str = "tools_off";

pub fn run(store: FileStore, rx: Receiver<Msg>, on_change: OnChange) {
    let transport = UreqTransport::new(concat!("stargrain-desktop/", env!("CARGO_PKG_VERSION")));
    let clock = LocalClock;
    let mut meter = Meter::new(&transport, &store, &clock).client_kind("desktop");
    let badge = |m: &Meter| m.badge().map(|b| (b.text, b.color));
    on_change(badge(&meter));

    loop {
        let msg = match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => {
                // Idle: send anything waiting in the outbox.
                if !Outbox::new(&store).pending().is_empty() && !meter.flush().sent.is_empty() {
                    on_change(badge(&meter));
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match msg {
            Msg::Usage(u) => {
                meter.record_measured(&u);
                on_change(badge(&meter));
            }
            Msg::Test(reply) => {
                let result = match meter.send_test() {
                    Delivery::Sent(_) => json!({"ok": true}),
                    Delivery::Queued { reason, .. } => {
                        json!({"ok": false, "error": reason, "queued": true})
                    }
                    Delivery::Skipped(reason) => json!({"ok": false, "error": reason}),
                };
                on_change(badge(&meter));
                let _ = reply.send(result);
            }
            Msg::Panel(reply) => {
                let _ = reply.send(panel(&meter, &store));
            }
            Msg::Summary(reply) => {
                let value = match meter.client().summary() {
                    Ok(s) => {
                        json!({"rows": summary_rows(&s), "more": summary_more(&s), "totals": s})
                    }
                    Err(e) => json!({"error": e.to_string()}),
                };
                let _ = reply.send(value);
            }
            Msg::SetCore(url, reply) => {
                let _ = reply.send(settings::set_api_base(&store, &url).map_err(|e| e.to_string()));
            }
            Msg::GatewayConfig(reply) => {
                let token = get_as::<String>(&store, GATEWAY_TOKEN).unwrap_or_else(|| {
                    let t = stargrain_gateway::new_token();
                    let _ = set_as(&store, GATEWAY_TOKEN, &t);
                    t
                });
                // On unless the user switched it off: measuring works out of the box.
                let _ = reply.send((get_as(&store, GATEWAY_ENABLED).unwrap_or(true), token));
            }
            Msg::SetGatewayEnabled(on) => {
                let _ = store.set(GATEWAY_ENABLED, json!(on));
            }
            Msg::ToolsOff(reply) => {
                let _ = reply.send(get_as(&store, TOOLS_OFF).unwrap_or_default());
            }
            Msg::SetToolOff(id, off) => {
                let mut list: Vec<String> = get_as(&store, TOOLS_OFF).unwrap_or_default();
                list.retain(|t| t != &id);
                if off {
                    list.push(id);
                }
                let _ = set_as(&store, TOOLS_OFF, &list);
            }
            Msg::FirstRun(what, reply) => {
                let key = format!("done:{what}");
                let first = get_as::<bool>(&store, &key).is_none();
                if first {
                    let _ = set_as(&store, &key, &true);
                }
                let _ = reply.send(first);
            }
        }
    }
}

/// Everything the panel shows that doesn't need the network.
fn panel(meter: &Meter, store: &FileStore) -> Value {
    let s = settings::load(store).ok();
    let latest = meter.latest();
    let outbox = Outbox::new(store);
    let last = latest.last.as_ref().map(|e| {
        json!({
            "code": e.indicator_code, "sji": e.job_sji, "rows": event_rows(e), "more": event_more(e),
            "source": e.source_layer, "provider": e.provider,
        })
    });
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "core": s.as_ref().map(|s| s.api_base.clone()),
        "default_core": settings::DEFAULT_API_BASE,
        "badge": meter.badge(),
        "last": last,
        "error": latest.error,
        "outbox": outbox.pending().len(),
        "outbox_dropped": outbox.dropped(),
        "state_file": store.path(),
    })
}
