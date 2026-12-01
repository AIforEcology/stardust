//! The application service every shell drives: capture adapters hand it observations or measured
//! usage, and it decides what counts, builds events, keeps them in the outbox, sends them to Core
//! and keeps what the panel shows. Mirrors the extension's `content.ts` + `background.ts`.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::adapters::{app_by_id, AppAdapter, Surface};
use crate::client::{ClientError, CoreClient, HttpTransport};
use crate::context::{account_turn, ContextTotals, MAX_TRACKED_CONVERSATIONS};
use crate::estimate::{estimate_tokens, iso_with_offset};
use crate::extract::Usage;
use crate::format::{badge_text, grade_color};
use crate::outbox::Outbox;
use crate::settings;
use crate::store::{get_as, set_as, KeyValueStore};
use crate::tracker::{ReplyTracker, Turn, TurnKind};
use crate::types::{EnrichedEvent, SourceLayer, UsageEvent};

/// A reply counts as finished once its length is unchanged for this many observations.
pub const STABLE_POLLS: u32 = 2;
/// Replies remembered per session to recognize re-rendered ones.
const MAX_REPORTED_PRINTS: usize = 5000;
const CONTEXT_KEY: &str = "context";
const LAST_KEY: &str = "last";
/// The most recent result from any source: what the badge shows, kept across restarts.
const LATEST_KEY: &str = "latest";

/// What the Test button sends: a realistic reply on a real, priced model (same as the extension's
/// `TEST_SAMPLE`). Change the model here and there when it's retired.
pub struct TestSample {
    pub provider: &'static str,
    pub model: &'static str,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

pub const TEST_SAMPLE: TestSample = TestSample {
    provider: "anthropic",
    model: "claude-sonnet-5-5",
    tokens_in: 1000,
    tokens_out: 250,
};

/// The clock port: current time and the local UTC offset (minutes east of UTC).
pub trait Clock {
    fn now_ms(&self) -> i64;
    fn offset_minutes(&self) -> i32;
}

/// A fixed time, for tests and replays.
pub struct FixedClock {
    pub unix_ms: i64,
    pub offset_minutes: i32,
}

impl Clock for FixedClock {
    fn now_ms(&self) -> i64 {
        self.unix_ms
    }
    fn offset_minutes(&self) -> i32 {
        self.offset_minutes
    }
}

/// One turn as a capture adapter sees it: counts, never text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservedTurn {
    /// Stable ID of the turn's element (accessibility runtime ID, node ID).
    pub id: String,
    pub kind: TurnKind,
    /// Characters of the counted text (the answer only, the typed text only).
    pub chars: u64,
    #[serde(default)]
    pub streaming: bool,
    /// `context::fingerprint` of the counted text, computed in the adapter.
    pub fingerprint: String,
    /// Model label recorded on this reply, when the app shows one per reply.
    #[serde(default)]
    pub model_label: Option<String>,
}

/// One look at an app's transcript, in display order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub app_id: String,
    pub surface: Surface,
    /// Identifies the conversation for running totals. Stays on the device.
    pub conversation_key: String,
    pub turns: Vec<ObservedTurn>,
    /// The app's model picker label, if visible.
    #[serde(default)]
    pub model_label: Option<String>,
    /// Estimated characters in turns before the first rendered one that the app hasn't rendered.
    #[serde(default)]
    pub hidden_chars_before: u64,
}

/// What the panel shows for one app surface: the extension's tab status line.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CaptureStatus {
    pub measuring: bool,
    pub replies_on_screen: u64,
    pub replies_sent: u64,
    /// Why nothing is measured, when the user switched it on but it can't run.
    pub problem: Option<String>,
}

impl CaptureStatus {
    /// The status line, worded like the extension's.
    pub fn line(&self, app_name: &str) -> String {
        if let Some(p) = &self.problem {
            return p.clone();
        }
        if !self.measuring {
            return format!("Measure is off for {app_name}.");
        }
        let n = self.replies_sent;
        let sent = format!("{n} new {} sent", if n == 1 { "reply" } else { "replies" });
        if self.replies_on_screen > 0 {
            format!("Measuring {app_name}: {sent} since it opened.")
        } else {
            format!(
                "Measuring {app_name}, but no replies found{}.",
                if n > 0 { "" } else { " yet" }
            )
        }
    }
}

/// The last result for an app surface (the extension's `TabState`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LastResult {
    pub last: Option<EnrichedEvent>,
    pub error: Option<String>,
}

/// What happened to one event.
#[derive(Debug, Clone, PartialEq)]
pub enum Delivery {
    Sent(Box<EnrichedEvent>),
    /// Kept in the outbox; it will be sent by a later flush.
    Queued {
        event_id: String,
        reason: String,
    },
    /// Not recorded (the reason says why).
    Skipped(String),
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct FlushReport {
    pub sent: Vec<EnrichedEvent>,
    /// Events Core refused as invalid; dropped so they can't block the outbox.
    pub rejected: usize,
    pub remaining: usize,
    pub error: Option<String>,
}

/// Badge for the most recent result: text and background color (extension `background.ts`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Badge {
    pub text: String,
    pub color: String,
}

pub struct Meter<'a> {
    transport: &'a dyn HttpTransport,
    store: &'a dyn KeyValueStore,
    clock: &'a dyn Clock,
    trackers: HashMap<(String, Surface), ReplyTracker<String>>,
    reported: HashSet<String>,
    reported_order: VecDeque<String>,
    status: HashMap<(String, Surface), CaptureStatus>,
    allow_unverified: bool,
    badge: Option<Badge>,
    client_kind: Option<&'static str>,
}

fn key(app_id: &str, surface: Surface) -> String {
    format!("{app_id}:{}", surface.as_str())
}

impl<'a> Meter<'a> {
    pub fn new(
        transport: &'a dyn HttpTransport,
        store: &'a dyn KeyValueStore,
        clock: &'a dyn Clock,
    ) -> Self {
        Self {
            transport,
            store,
            clock,
            trackers: HashMap::new(),
            reported: HashSet::new(),
            reported_order: VecDeque::new(),
            status: HashMap::new(),
            allow_unverified: false,
            badge: None,
            client_kind: None,
        }
    }

    /// Capture on surfaces whose adapter isn't verified on the live app yet. For developing and
    /// testing adapters only; release shells never set it.
    pub fn allow_unverified(mut self, allow: bool) -> Self {
        self.allow_unverified = allow;
        self
    }

    /// Which client this is (`desktop`, `cli`, `android`, `ios`), sent to Core when registering.
    pub fn client_kind(mut self, kind: &'static str) -> Self {
        self.client_kind = Some(kind);
        self
    }

    pub fn client(&self) -> CoreClient<'a> {
        CoreClient::new(self.transport, self.store).with_client(self.client_kind)
    }

    pub fn status(&self, app_id: &str, surface: Surface) -> CaptureStatus {
        self.status
            .get(&(app_id.to_owned(), surface))
            .cloned()
            .unwrap_or_default()
    }

    /// The badge for the most recent result, including one from before a restart.
    pub fn badge(&self) -> Option<Badge> {
        if let Some(b) = &self.badge {
            return Some(b.clone());
        }
        let latest = self.latest();
        if latest.error.is_some() {
            return Some(Badge {
                text: "!".into(),
                color: "#777".into(),
            });
        }
        let code = latest.last?.indicator_code;
        let grade = code.chars().next().unwrap_or('?');
        Some(Badge {
            text: badge_text(&code),
            color: grade_color(grade).unwrap_or("#555").to_owned(),
        })
    }

    /// The most recent result from any source (app, gateway, Test button).
    pub fn latest(&self) -> LastResult {
        get_as(self.store, LATEST_KEY).unwrap_or_default()
    }

    pub fn last(&self, app_id: &str, surface: Surface) -> LastResult {
        let all: HashMap<String, LastResult> = get_as(self.store, LAST_KEY).unwrap_or_default();
        all.get(&key(app_id, surface)).cloned().unwrap_or_default()
    }

    fn now(&self) -> String {
        iso_with_offset(self.clock.now_ms(), self.clock.offset_minutes())
    }

    /// Feed one observation of an app's transcript. Returns what happened to each reply that
    /// finished in it.
    pub fn observe(&mut self, obs: &Observation) -> Vec<Delivery> {
        let Some(adapter) = app_by_id(&obs.app_id) else {
            return vec![Delivery::Skipped(format!(
                "no adapter for {:?}",
                obs.app_id
            ))];
        };
        let sk = (obs.app_id.clone(), obs.surface);
        let enabled = settings::load(self.store)
            .map(|s| s.is_enabled(&obs.app_id, obs.surface))
            .unwrap_or(false);
        let verified = self.allow_unverified || adapter.capture_verified(obs.surface);
        let status = self.status.entry(sk.clone()).or_default();
        status.replies_on_screen = obs
            .turns
            .iter()
            .filter(|t| t.kind == TurnKind::Reply)
            .count() as u64;
        status.measuring = enabled && verified;
        status.problem = (enabled && !verified).then(|| {
            format!(
                "{} on {} isn't supported yet: its layout hasn't been checked.",
                adapter.name,
                obs.surface.as_str()
            )
        });
        if !status.measuring {
            return Vec::new();
        }

        let turns: Vec<Turn<String>> = obs
            .turns
            .iter()
            .map(|t| Turn {
                id: t.id.clone(),
                kind: t.kind,
                chars: t.chars,
                streaming: t.streaming,
            })
            .collect();
        let finished = self
            .trackers
            .entry(sk.clone())
            .or_insert_with(|| ReplyTracker::new(STABLE_POLLS))
            .observe(&turns);

        let mut out = Vec::new();
        for f in finished {
            let Some(reply) = obs.turns.iter().find(|t| t.id == f.reply.id) else {
                continue;
            };
            let print = format!("{}|{}", obs.conversation_key, reply.fingerprint);
            if !self.reported.insert(print.clone()) {
                continue; // the same reply, re-rendered
            }
            self.reported_order.push_back(print);
            while self.reported_order.len() > MAX_REPORTED_PRINTS {
                if let Some(old) = self.reported_order.pop_front() {
                    self.reported.remove(&old);
                }
            }
            if let Some(s) = self.status.get_mut(&sk) {
                s.replies_sent += 1;
            }
            let user = f
                .user
                .as_ref()
                .and_then(|u| obs.turns.iter().find(|t| t.id == u.id));
            out.push(self.report(adapter, obs, reply, user));
        }
        out
    }

    /// Context before `user` for a conversation with no running total: what's rendered before it,
    /// plus the adapter's estimate for turns it hasn't rendered (extension `measuredContextBefore`).
    fn measured_context_before(
        obs: &Observation,
        user: Option<&ObservedTurn>,
        reply: &ObservedTurn,
    ) -> u64 {
        let boundary = user.unwrap_or(reply);
        let end = obs
            .turns
            .iter()
            .position(|t| t.id == boundary.id)
            .unwrap_or(0);
        let rendered: u64 = obs.turns[..end]
            .iter()
            .filter(|t| t.id != reply.id)
            .map(|t| t.chars)
            .sum();
        rendered + obs.hidden_chars_before
    }

    fn report(
        &mut self,
        adapter: &AppAdapter,
        obs: &Observation,
        reply: &ObservedTurn,
        user: Option<&ObservedTurn>,
    ) -> Delivery {
        let user_chars = user.map_or(0, |u| u.chars);
        let mut totals: ContextTotals = get_as(self.store, CONTEXT_KEY).unwrap_or_default();
        let prior = totals
            .get(&obs.conversation_key)
            .unwrap_or_else(|| Self::measured_context_before(obs, user, reply));
        let turn = account_turn(prior, user_chars, reply.chars);
        totals.remember(
            &obs.conversation_key,
            turn.next_context_chars,
            MAX_TRACKED_CONVERSATIONS,
        );
        if let Err(e) = set_as(self.store, CONTEXT_KEY, &totals) {
            return Delivery::Skipped(e.to_string());
        }

        let model = reply
            .model_label
            .as_deref()
            .and_then(|l| adapter.parse_model(l))
            .or_else(|| {
                obs.model_label
                    .as_deref()
                    .and_then(|l| adapter.parse_model(l))
            })
            .unwrap_or_else(|| "unknown".into());
        // Re-check consent at send time too, as the extension's service worker does.
        if !settings::load(self.store)
            .map(|s| s.is_enabled(&adapter.id, obs.surface))
            .unwrap_or(false)
        {
            return Delivery::Skipped("measure was switched off".into());
        }
        let event = UsageEvent {
            event_id: None,
            source_layer: if obs.surface == Surface::Web {
                SourceLayer::BrowserExt
            } else {
                SourceLayer::ChatPlugin
            },
            provider: adapter.provider.clone(),
            model,
            region: None,
            timestamp: self.now(),
            tokens_in: Some(estimate_tokens(turn.input_chars)),
            tokens_out: Some(estimate_tokens(reply.chars)),
            tokens_estimated: true,
            user_id: None,
        };
        self.deliver(event, &key(&adapter.id, obs.surface))
    }

    /// Record measured usage from an API response or a tool's telemetry (gateway, OTLP receiver,
    /// CLI). The caller is responsible for consent: the user pointed the app at the gateway, or
    /// ran the command.
    pub fn record_measured(&mut self, usage: &Usage) -> Delivery {
        let event = UsageEvent {
            event_id: None,
            source_layer: SourceLayer::InfraAgent,
            provider: usage.provider.slug().to_owned(),
            model: usage.model.clone(),
            region: None,
            timestamp: self.now(),
            tokens_in: Some(usage.tokens_in),
            tokens_out: Some(usage.tokens_out),
            tokens_estimated: false,
            user_id: None,
        };
        self.deliver(event, &format!("{}:api", usage.provider.slug()))
    }

    /// Record a conversation the user shared on purpose (share sheet, share intent): character
    /// counts only, Estimated.
    pub fn record_shared(
        &mut self,
        app_id: &str,
        input_chars: u64,
        output_chars: u64,
        model_label: Option<&str>,
    ) -> Delivery {
        let Some(adapter) = app_by_id(app_id) else {
            return Delivery::Skipped(format!("no adapter for {app_id:?}"));
        };
        let event = UsageEvent {
            event_id: None,
            source_layer: SourceLayer::ChatPlugin,
            provider: adapter.provider.clone(),
            model: model_label
                .and_then(|l| adapter.parse_model(l))
                .unwrap_or_else(|| "unknown".into()),
            region: None,
            timestamp: self.now(),
            tokens_in: Some(estimate_tokens(input_chars)),
            tokens_out: Some(estimate_tokens(output_chars)),
            tokens_estimated: true,
            user_id: None,
        };
        self.deliver(event, &format!("{app_id}:shared"))
    }

    /// The Test button: a fixed, priced sample through the same path as a real reply.
    pub fn send_test(&mut self) -> Delivery {
        let event = UsageEvent {
            event_id: None,
            source_layer: SourceLayer::ChatPlugin,
            provider: TEST_SAMPLE.provider.into(),
            model: TEST_SAMPLE.model.into(),
            region: None,
            timestamp: self.now(),
            tokens_in: Some(TEST_SAMPLE.tokens_in),
            tokens_out: Some(TEST_SAMPLE.tokens_out),
            tokens_estimated: true,
            user_id: None,
        };
        self.deliver(event, "test")
    }

    fn deliver(&mut self, event: UsageEvent, result_key: &str) -> Delivery {
        let id = match Outbox::new(self.store).push(event) {
            Ok(id) => id,
            Err(e) => return Delivery::Skipped(e.to_string()),
        };
        let report = self.flush_inner(Some((&id, result_key)));
        if let Some(e) = report.sent.into_iter().find(|e| e.event_id == id) {
            return Delivery::Sent(Box::new(e));
        }
        let reason = report.error.unwrap_or_else(|| "waiting to send".into());
        if Outbox::new(self.store)
            .pending()
            .iter()
            .any(|e| e.event_id.as_deref() == Some(id.as_str()))
        {
            Delivery::Queued {
                event_id: id,
                reason,
            }
        } else {
            Delivery::Skipped(reason)
        }
    }

    /// Send everything in the outbox, oldest first. Stops at the first failure to reach Core.
    pub fn flush(&mut self) -> FlushReport {
        self.flush_inner(None)
    }

    fn flush_inner(&mut self, current: Option<(&str, &str)>) -> FlushReport {
        let outbox = Outbox::new(self.store);
        let client = self.client();
        let mut report = FlushReport::default();
        for event in outbox.pending() {
            let id = event.event_id.clone().unwrap_or_default();
            let result_key = current.filter(|(cid, _)| *cid == id).map(|(_, k)| k);
            match client.send_event(&event) {
                Ok(enriched) => {
                    let _ = outbox.remove(&id);
                    self.set_last(
                        result_key,
                        LastResult {
                            last: Some(enriched.clone()),
                            error: None,
                        },
                        &enriched,
                    );
                    report.sent.push(enriched);
                }
                // Core refused the event itself (validation): drop it so it can't block the rest.
                // Auth (401, 403), timeouts and rate limits keep it for a later flush.
                Err(ClientError::Status(s))
                    if (400..500).contains(&s) && ![401, 403, 408, 429].contains(&s) =>
                {
                    let _ = outbox.remove(&id);
                    report.rejected += 1;
                    report.error = Some(ClientError::Status(s).to_string());
                    self.set_error(result_key, report.error.clone().unwrap_or_default());
                }
                Err(e) => {
                    report.error = Some(e.to_string());
                    self.set_error(result_key, e.to_string());
                    break;
                }
            }
        }
        report.remaining = outbox.pending().len();
        report
    }

    fn set_last(&mut self, result_key: Option<&str>, value: LastResult, enriched: &EnrichedEvent) {
        let grade = enriched.indicator_code.chars().next().unwrap_or('?');
        self.badge = Some(Badge {
            text: badge_text(&enriched.indicator_code),
            color: grade_color(grade).unwrap_or("#555").to_owned(),
        });
        let _ = set_as(self.store, LATEST_KEY, &value);
        if let Some(k) = result_key {
            let mut all: HashMap<String, LastResult> =
                get_as(self.store, LAST_KEY).unwrap_or_default();
            all.insert(k.to_owned(), value);
            let _ = set_as(self.store, LAST_KEY, &all);
        }
    }

    fn set_error(&mut self, result_key: Option<&str>, error: String) {
        self.badge = Some(Badge {
            text: "!".into(),
            color: "#777".into(),
        });
        let latest = LastResult {
            last: None,
            error: Some(error.clone()),
        };
        let _ = set_as(self.store, LATEST_KEY, &latest);
        if let Some(k) = result_key {
            let mut all: HashMap<String, LastResult> =
                get_as(self.store, LAST_KEY).unwrap_or_default();
            all.insert(
                k.to_owned(),
                LastResult {
                    last: None,
                    error: Some(error),
                },
            );
            let _ = set_as(self.store, LAST_KEY, &all);
        }
    }
}
