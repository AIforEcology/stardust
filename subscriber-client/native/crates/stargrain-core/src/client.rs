//! Stargrain Core client: install registration, events and summaries, with the extension's key
//! rules (extension design §3.1, §3.6):
//!
//! - Keys are kept **per Core address**, so switching Cores never sends one Core's key to another.
//! - A Core without self-registration answers `POST /v1/installs` with 404; the client then uses
//!   its local ID and no key.
//! - A `401` for an unknown key (Core was reset): forget the key, register once more, retry once.
//! - A `401` with `key_revoked: true`: stop. Never re-register, since that would undo the revocation.
//!
//! Network access goes through the [`HttpTransport`] port.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::settings;
use crate::store::{get_as, set_as, KeyValueStore, StoreError};
use crate::types::{EnrichedEvent, SourceLayer, Summary, UsageEvent};

#[derive(Debug, Clone, PartialEq)]
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// The network port. Implementations must return non-2xx statuses as responses, not errors;
/// `Err` is only for failures to reach Core at all.
pub trait HttpTransport {
    fn send(&self, req: HttpRequest) -> Result<HttpResponse, String>;
}

#[derive(Debug)]
pub enum ClientError {
    /// Core couldn't be reached.
    Unreachable(String),
    /// Core revoked this install's key; nothing is sent until the operator restores it.
    KeyRevoked,
    /// `POST /v1/installs` failed with this status.
    Registration(u16),
    /// Core answered with this status.
    Status(u16),
    /// Core's answer couldn't be read.
    Decode(String),
    Store(StoreError),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Unreachable(e) => write!(f, "Can't reach Stargrain Core: {e}"),
            ClientError::KeyRevoked => f.write_str(
                "This install's key was revoked by the Stargrain Core operator, so nothing is being sent. Contact them to restore it.",
            ),
            ClientError::Registration(s) => write!(f, "Couldn't register with Stargrain Core ({s})"),
            ClientError::Status(s) => write!(f, "Stargrain Core returned {s}"),
            ClientError::Decode(e) => write!(f, "Unexpected answer from Stargrain Core: {e}"),
            ClientError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<StoreError> for ClientError {
    fn from(e: StoreError) -> Self {
        ClientError::Store(e)
    }
}

/// A Core's answer to `POST /v1/installs`. `key` is `None` when that Core doesn't issue keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Credentials {
    pub key: Option<String>,
    pub user_id: Option<String>,
}

fn cred_key(api_base: &str) -> String {
    format!("auth:{api_base}")
}

/// Whether a 422 from Core is about `source_layer` (FastAPI lists the field in `detail[].loc`).
fn rejects_source_layer(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("detail").and_then(Value::as_array).cloned())
        .is_some_and(|d| {
            d.iter().any(|e| {
                e.get("loc")
                    .and_then(Value::as_array)
                    .is_some_and(|l| l.iter().any(|x| x == "source_layer"))
            })
        })
}

/// Percent-encode a query value (RFC 3986 unreserved characters pass through).
fn encode_query(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub struct CoreClient<'a> {
    transport: &'a dyn HttpTransport,
    store: &'a dyn KeyValueStore,
    client: Option<&'static str>,
}

impl<'a> CoreClient<'a> {
    pub fn new(transport: &'a dyn HttpTransport, store: &'a dyn KeyValueStore) -> Self {
        Self {
            transport,
            store,
            client: None,
        }
    }

    /// Which client this is (`desktop`, `cli`, `android`, `ios`), told to Core when registering so
    /// operators can tell installs apart. Cores older than this feature ignore it.
    pub fn with_client(mut self, client: Option<&'static str>) -> Self {
        self.client = client;
        self
    }

    fn api_base(&self) -> Result<String, ClientError> {
        Ok(settings::load(self.store)?.api_base)
    }

    /// This install's credentials for the current Core, registering on first use.
    pub fn credentials(&self) -> Result<Credentials, ClientError> {
        let base = self.api_base()?;
        if let Some(c) = get_as::<Credentials>(self.store, &cred_key(&base)) {
            return Ok(c);
        }
        let (headers, body) = match self.client {
            Some(c) => (
                vec![("content-type".to_owned(), "application/json".to_owned())],
                Some(serde_json::to_vec(&serde_json::json!({ "client": c })).expect("JSON")),
            ),
            None => (vec![], None),
        };
        let r = self
            .transport
            .send(HttpRequest {
                method: "POST",
                url: format!("{base}/v1/installs"),
                headers,
                body,
            })
            .map_err(ClientError::Unreachable)?;
        let creds = if r.status == 404 {
            Credentials {
                key: None,
                user_id: None,
            }
        } else if r.ok() {
            #[derive(Deserialize)]
            struct Registered {
                key: String,
                user_id: String,
            }
            let body: Registered =
                serde_json::from_slice(&r.body).map_err(|e| ClientError::Decode(e.to_string()))?;
            Credentials {
                key: Some(body.key),
                user_id: Some(body.user_id),
            }
        } else {
            return Err(ClientError::Registration(r.status));
        };
        set_as(self.store, &cred_key(&base), &creds)?;
        Ok(creds)
    }

    /// Forget the current Core's key; the next request registers again.
    pub fn clear_credentials(&self) -> Result<(), ClientError> {
        let base = self.api_base()?;
        Ok(self.store.remove(&cred_key(&base))?)
    }

    /// The user ID to put on events and summary queries: Core's, or the local one.
    pub fn current_user_id(&self) -> Result<String, ClientError> {
        let s = settings::load(self.store)?;
        Ok(self
            .credentials()
            .ok()
            .and_then(|c| c.user_id)
            .unwrap_or(s.user_id))
    }

    /// A request to Core with this install's key, applying the re-register and revocation rules.
    pub fn fetch(
        &self,
        method: &'static str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<HttpResponse, ClientError> {
        let base = self.api_base()?;
        let body = body.map(|b| serde_json::to_vec(b).expect("JSON value serializes"));
        for attempt in 0.. {
            let creds = self.credentials()?;
            let mut headers = Vec::new();
            if body.is_some() {
                headers.push(("content-type".to_owned(), "application/json".to_owned()));
            }
            if let Some(key) = &creds.key {
                headers.push(("authorization".to_owned(), format!("Bearer {key}")));
            }
            let r = self
                .transport
                .send(HttpRequest {
                    method,
                    url: format!("{base}{path}"),
                    headers,
                    body: body.clone(),
                })
                .map_err(ClientError::Unreachable)?;
            if r.status == 401 && creds.key.is_some() {
                let revoked = serde_json::from_slice::<Value>(&r.body)
                    .ok()
                    .and_then(|v| v.get("key_revoked").and_then(Value::as_bool))
                    == Some(true);
                if revoked {
                    return Err(ClientError::KeyRevoked);
                }
                if attempt == 0 {
                    self.clear_credentials()?;
                    continue;
                }
            }
            return Ok(r);
        }
        unreachable!("the loop returns")
    }

    /// Send one usage event; returns Core's enriched event.
    ///
    /// The user is set here, at send time, not when the event was captured: with a key, Core
    /// records the event under the key's user (and refuses an event naming another user), so
    /// `user_id` is left out. An event queued before a re-registration then lands under the new
    /// ID instead of being refused. A Core that issues no keys gets the local ID.
    pub fn send_event(&self, event: &UsageEvent) -> Result<EnrichedEvent, ClientError> {
        let mut event = event.clone();
        event.user_id = match self.credentials()?.key {
            Some(_) => None,
            None => Some(settings::load(self.store)?.user_id),
        };
        let body = serde_json::to_value(&event).expect("event serializes");
        let mut r = self.fetch("POST", "/v1/events", Some(&body))?;
        // A Core older than spec v1.8 doesn't know native_app (spec §12.10): send it as chat_plugin,
        // the layer native captures used before.
        if r.status == 422
            && event.source_layer == SourceLayer::NativeApp
            && rejects_source_layer(&r.body)
        {
            event.source_layer = SourceLayer::ChatPlugin;
            let body = serde_json::to_value(&event).expect("event serializes");
            r = self.fetch("POST", "/v1/events", Some(&body))?;
        }
        if !r.ok() {
            return Err(ClientError::Status(r.status));
        }
        serde_json::from_slice(&r.body).map_err(|e| ClientError::Decode(e.to_string()))
    }

    /// This install's totals and overall indicator code.
    pub fn summary(&self) -> Result<Summary, ClientError> {
        let user = self.current_user_id()?;
        let r = self.fetch(
            "GET",
            &format!("/v1/summary?user_id={}", encode_query(&user)),
            None,
        )?;
        if !r.ok() {
            return Err(ClientError::Status(r.status));
        }
        serde_json::from_slice(&r.body).map_err(|e| ClientError::Decode(e.to_string()))
    }

    /// Core's health check (`GET /healthz`), unauthenticated.
    pub fn health(&self) -> Result<Value, ClientError> {
        let base = self.api_base()?;
        let r = self
            .transport
            .send(HttpRequest {
                method: "GET",
                url: format!("{base}/healthz"),
                headers: vec![],
                body: None,
            })
            .map_err(ClientError::Unreachable)?;
        if !r.ok() {
            return Err(ClientError::Status(r.status));
        }
        serde_json::from_slice(&r.body).map_err(|e| ClientError::Decode(e.to_string()))
    }
}
