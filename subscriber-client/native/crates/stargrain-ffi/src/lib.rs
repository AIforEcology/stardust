//! The Stargrain core for the mobile shells (native-clients.md §3, §6): Kotlin on Android and
//! Swift on iOS call this through UniFFI.
//!
//! One [`Stargrain`] per process owns the [`Meter`] on its own thread, so its in-memory state
//! (dedupe, badge) lives as long as the app. Results come back as JSON in the same shape the desktop panel uses, so every
//! shell renders the same rows and wording from `stargrain_core::format`.

use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use stargrain_core::format::{event_more, event_rows, summary_more, summary_rows};
use stargrain_core::meter::{Delivery, Meter};
use stargrain_core::outbox::Outbox;
use stargrain_core::settings;
use stargrain_core::share::parse_shared;
use stargrain_core::store::FileStore;
use stargrain_platform::{LocalClock, UreqTransport};

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
pub enum StargrainError {
    Failed(String),
}

impl std::fmt::Display for StargrainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StargrainError::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for StargrainError {}

/// A job for the core thread: it gets the Meter and the store, and answers with a string.
type Job = Box<dyn for<'a> FnOnce(&mut Meter<'a>, &FileStore) -> String + Send>;

/// The core, for one app process. The Meter isn't thread-safe and Kotlin or Swift may call from
/// any thread, so it lives on its own thread (as on desktop) and each call is a job sent to it.
#[derive(uniffi::Object)]
pub struct Stargrain {
    jobs: Mutex<Sender<(Job, Sender<String>)>>,
}

impl Stargrain {
    fn call(
        &self,
        job: impl for<'a> FnOnce(&mut Meter<'a>, &FileStore) -> String + Send + 'static,
    ) -> String {
        let (tx, rx) = channel();
        let sent = self
            .jobs
            .lock()
            .map(|j| j.send((Box::new(job), tx)).is_ok())
            .unwrap_or(false);
        if !sent {
            return json!({"ok": false, "error": "Stargrain core stopped"}).to_string();
        }
        rx.recv()
            .unwrap_or_else(|_| json!({"ok": false, "error": "Stargrain core stopped"}).to_string())
    }
}

fn delivery_json(d: Delivery) -> Value {
    match d {
        Delivery::Sent(e) => json!({"ok": true, "code": e.indicator_code}),
        Delivery::Queued { reason, .. } => json!({"ok": false, "queued": true, "error": reason}),
        Delivery::Skipped(reason) => json!({"ok": false, "error": reason}),
    }
}

#[uniffi::export]
impl Stargrain {
    /// `state_dir`: the app's private files folder (`Context.filesDir` on Android).
    /// `client_kind`: `android` or `ios`, recorded with the install in Core.
    #[uniffi::constructor]
    pub fn new(state_dir: String, client_kind: String) -> Result<Arc<Self>, StargrainError> {
        let path = std::path::Path::new(&state_dir).join("state.json");
        let kind: &'static str = match client_kind.as_str() {
            "android" => "android",
            "ios" => "ios",
            _ => "cli",
        };
        let (jobs, inbox) = channel::<(Job, Sender<String>)>();
        let (ready_tx, ready_rx) = channel::<Result<(), String>>();
        std::thread::Builder::new()
            .name("stargrain-core".into())
            .spawn(move || {
                let store = match FileStore::open(path) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let transport =
                    UreqTransport::new(&format!("stargrain-{kind}/{}", env!("CARGO_PKG_VERSION")));
                let clock = LocalClock;
                let mut meter = Meter::new(&transport, &store, &clock).client_kind(kind);
                let _ = ready_tx.send(Ok(()));
                for (job, reply) in inbox {
                    let _ = reply.send(job(&mut meter, &store));
                }
            })
            .map_err(|e| StargrainError::Failed(e.to_string()))?;
        ready_rx
            .recv()
            .map_err(|_| StargrainError::Failed("Stargrain core didn't start".into()))?
            .map_err(StargrainError::Failed)?;
        Ok(Arc::new(Self {
            jobs: Mutex::new(jobs),
        }))
    }

    /// Everything the main screen shows that doesn't need the network (JSON).
    pub fn panel(&self) -> String {
        self.call(|meter, store| {
            let s = settings::load(store).ok();
            let latest = meter.latest();
            let outbox = Outbox::new(store);
            let last = latest.last.as_ref().map(|e| {
                json!({
                    "code": e.indicator_code, "sji": e.job_sji, "rows": event_rows(e),
                    "more": event_more(e), "source": e.source_layer, "provider": e.provider,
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
            })
            .to_string()
        })
    }

    /// The badge text and color for the Quick Settings tile and widgets, as JSON or `null`.
    pub fn badge(&self) -> String {
        self.call(|meter, _| json!(meter.badge()).to_string())
    }

    /// Your totals from Core (JSON: `rows`, `more`, `totals`, or `error`).
    pub fn summary(&self) -> String {
        self.call(|meter, _| {
            match meter.client().summary() {
                Ok(s) => json!({"rows": summary_rows(&s), "more": summary_more(&s), "totals": s}),
                Err(e) => json!({"error": e.to_string()}),
            }
            .to_string()
        })
    }

    /// The Test button (JSON: `ok`, `code` or `error`).
    pub fn send_test(&self) -> String {
        self.call(|meter, _| delivery_json(meter.send_test()).to_string())
    }

    /// Look at shared text without recording it (JSON: `app_id`, `input_chars`, `output_chars`,
    /// `turns`, or `error`), so the share screen can show what will be counted first.
    pub fn inspect_shared(&self, text: String, source_package: Option<String>) -> String {
        match parse_shared(&text, source_package.as_deref()) {
            Ok(s) => json!({
                "app_id": s.app_id, "input_chars": s.input_chars,
                "output_chars": s.output_chars, "turns": s.turns,
            }),
            Err(e) => json!({"error": e.message()}),
        }
        .to_string()
    }

    /// Record shared text as an Estimated event under `app_id` (the user confirmed it or picked
    /// it). Only the character counts are used; the text isn't kept.
    pub fn record_shared(
        &self,
        app_id: String,
        text: String,
        model_label: Option<String>,
    ) -> String {
        let s = match parse_shared(&text, None) {
            Ok(s) => s,
            Err(e) => return json!({"ok": false, "error": e.message()}).to_string(),
        };
        drop(text);
        self.call(move |meter, _| {
            delivery_json(meter.record_shared(
                &app_id,
                s.input_chars,
                s.output_chars,
                model_label.as_deref(),
            ))
            .to_string()
        })
    }

    /// Use another Core (https, or http for localhost). Returns the address saved.
    pub fn set_core(&self, url: String) -> Result<String, StargrainError> {
        let r = self.call(move |_, store| match settings::set_api_base(store, &url) {
            Ok(saved) => json!({"ok": saved}).to_string(),
            Err(e) => json!({"error": e.to_string()}).to_string(),
        });
        let v: Value = serde_json::from_str(&r).unwrap_or_default();
        match v["ok"].as_str() {
            Some(saved) => Ok(saved.to_owned()),
            None => Err(StargrainError::Failed(
                v["error"].as_str().unwrap_or("couldn't save").to_owned(),
            )),
        }
    }

    /// Send events waiting in the outbox; returns how many were sent.
    pub fn flush(&self) -> u32 {
        self.call(|meter, _| meter.flush().sent.len().to_string())
            .parse()
            .unwrap_or(0)
    }

    /// The AI apps a shared conversation can be filed under (JSON: `[{id, name}]`).
    pub fn apps(&self) -> String {
        json!(stargrain_core::adapters::apps()
            .iter()
            .filter(|a| a.id != "ollama")
            .map(|a| json!({"id": a.id, "name": a.name}))
            .collect::<Vec<_>>())
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("stargrain-ffi-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.to_string_lossy().into_owned()
    }

    #[test]
    fn panel_and_share_inspection_work_offline() {
        let s = Stargrain::new(tmp("panel"), "android".into()).unwrap();
        let p: Value = serde_json::from_str(&s.panel()).unwrap();
        assert!(p["last"].is_null());
        let i: Value =
            serde_json::from_str(&s.inspect_shared("You: hi\nClaude: hello".into(), None)).unwrap();
        assert_eq!(i["app_id"], "claude");
        assert_eq!(
            (i["input_chars"].as_u64(), i["output_chars"].as_u64()),
            (Some(2), Some(5))
        );
        let link: Value =
            serde_json::from_str(&s.inspect_shared("https://claude.ai/share/x".into(), None))
                .unwrap();
        assert!(link["error"].as_str().unwrap().contains("link"));
        let apps: Value = serde_json::from_str(&s.apps()).unwrap();
        assert!(apps
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "chatgpt"));
    }
}
