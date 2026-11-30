//! The core's ports on desktop operating systems (Windows, macOS, Linux) and in the CLI.
//! Mobile shells implement the same traits with their own platform APIs.

use std::path::PathBuf;
use std::time::Duration;

use stargrain_core::client::{HttpRequest, HttpResponse, HttpTransport};
use stargrain_core::meter::Clock;

/// HTTP through ureq. Non-2xx statuses come back as responses, as the port requires.
pub struct UreqTransport(ureq::Agent);

impl UreqTransport {
    pub fn new(user_agent: &str) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(user_agent)
            .build();
        Self(config.into())
    }
}

impl HttpTransport for UreqTransport {
    fn send(&self, req: HttpRequest) -> Result<HttpResponse, String> {
        let result = match req.method {
            "GET" => {
                let mut r = self.0.get(&req.url);
                for (k, v) in &req.headers {
                    r = r.header(k, v);
                }
                r.call()
            }
            _ => {
                let mut r = self.0.post(&req.url);
                for (k, v) in &req.headers {
                    r = r.header(k, v);
                }
                match &req.body {
                    Some(b) => r.send(&b[..]),
                    None => r.send_empty(),
                }
            }
        };
        let mut resp = result.map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_vec().map_err(|e| e.to_string())?;
        Ok(HttpResponse { status, body })
    }
}

/// The system clock with the local UTC offset.
pub struct LocalClock;

impl Clock for LocalClock {
    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
    fn offset_minutes(&self) -> i32 {
        chrono::Local::now().offset().local_minus_utc() / 60
    }
}

/// Where a client keeps its state: `$STARGRAIN_HOME/state.json`, or the platform's app-data folder
/// (`%APPDATA%\Stargrain`, `~/Library/Application Support/Stargrain`, `$XDG_CONFIG_HOME/stargrain`).
pub fn state_path() -> PathBuf {
    if let Some(home) = std::env::var_os("STARGRAIN_HOME") {
        return PathBuf::from(home).join("state.json");
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("Stargrain"))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library/Application Support/Stargrain"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|p| p.join("stargrain"))
    };
    base.unwrap_or_else(|| PathBuf::from(".stargrain"))
        .join("state.json")
}
