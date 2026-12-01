//! Event, summary and result types, mirroring `schema/usage-event.schema.json`,
//! `schema/enriched-event.schema.json` and the extension's `src/types.ts` (spec §7).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SourceLayer {
    ChatPlugin,
    BrowserExt,
    InfraAgent,
    /// Spec v1.8 (§7, §12.10): usage a native app measures from the screen.
    NativeApp,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ConfidenceTier {
    Measured,
    Modeled,
    Estimated,
}

/// One AI operation, as sent to `POST /v1/events`. Counts and metadata only.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UsageEvent {
    /// Set by the client when the event is captured, so a retried send is stored once
    /// (Core ignores an `event_id` it already has).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    pub source_layer: SourceLayer,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// ISO 8601 with the client's local UTC offset: when the energy was used, not when sent.
    pub timestamp: String,
    #[serde(default)]
    pub tokens_in: Option<u64>,
    #[serde(default)]
    pub tokens_out: Option<u64>,
    #[serde(default)]
    pub tokens_estimated: bool,
    #[serde(default)]
    pub user_id: Option<String>,
}

/// Core's answer to `POST /v1/events`. Fields Core added after this client was built are ignored;
/// fields older Cores lack default to `None`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct EnrichedEvent {
    pub event_id: String,
    pub source_layer: SourceLayer,
    pub provider: String,
    pub model: String,
    pub timestamp: String,
    #[serde(default)]
    pub tokens_in: Option<u64>,
    #[serde(default)]
    pub tokens_out: Option<u64>,
    #[serde(default)]
    pub tokens_estimated: bool,
    #[serde(default)]
    pub user_id: Option<String>,
    pub job_sji: String,
    pub cost_usd: Option<f64>,
    pub energy_wh: f64,
    #[serde(default)]
    pub grid_intensity_g_per_kwh: f64,
    pub co2e_g: f64,
    pub water_ml: f64,
    #[serde(default)]
    pub water_onsite_ml: Option<f64>,
    #[serde(default)]
    pub water_offsite_ml: Option<f64>,
    #[serde(default)]
    pub heat_rejected_wh: Option<f64>,
    pub confidence_tier: ConfidenceTier,
    pub indicator_code: String,
    pub energy_source_code: String,
    #[serde(default)]
    pub energy_mix_breakdown: Option<Map<String, Value>>,
    pub grid_style: String,
    #[serde(default)]
    pub grid_majority_share_pct: Option<f64>,
    #[serde(default)]
    pub grid_diversified: bool,
    #[serde(default)]
    pub model_tier: String,
    #[serde(default)]
    pub methodology_version: String,
}

/// `GET /v1/summary`: an install's own totals.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Summary {
    pub events: u64,
    #[serde(default)]
    pub tokens_in: u64,
    #[serde(default)]
    pub tokens_out: u64,
    pub cost_usd: f64,
    #[serde(default)]
    pub cost_unknown_events: u64,
    pub energy_wh: f64,
    pub co2e_g: f64,
    pub water_ml: f64,
    #[serde(default)]
    pub water_onsite_ml: Option<f64>,
    #[serde(default)]
    pub water_offsite_ml: Option<f64>,
    #[serde(default)]
    pub water_unsplit_ml: Option<f64>,
    #[serde(default)]
    pub heat_rejected_wh: Option<f64>,
    pub indicator_code: Option<String>,
}
