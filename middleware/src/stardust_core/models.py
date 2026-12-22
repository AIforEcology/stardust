"""Event models mirroring schema/usage-event.schema.json and enriched-event.schema.json (spec §7)."""

from __future__ import annotations

from datetime import datetime
from enum import Enum
from typing import Dict, Optional
from uuid import UUID, uuid4

from pydantic import BaseModel, ConfigDict, Field, model_validator


class SourceLayer(str, Enum):
    chat_plugin = "chat_plugin"
    browser_ext = "browser_ext"
    infra_agent = "infra_agent"
    # Spec v1.8 (§7, §12.10): usage a native app measures from the screen (accessibility capture, a shared conversation).
    native_app = "native_app"


class ConfidenceTier(str, Enum):
    measured = "measured"
    modeled = "modeled"
    estimated = "estimated"


class ServiceTier(str, Enum):
    """How the provider billed the call. Providers discount batch and flex, and charge more for priority."""

    standard = "standard"
    batch = "batch"
    flex = "flex"
    priority = "priority"


class GridStyle(str, Enum):
    dedicated = "dedicated"
    grid_blend = "grid-blend"


class UsageEvent(BaseModel):
    model_config = ConfigDict(extra="forbid", protected_namespaces=())

    event_id: UUID = Field(default_factory=uuid4)
    source_layer: SourceLayer
    provider: str = Field(min_length=1)
    model: str = Field(min_length=1)
    region: Optional[str] = None
    timestamp: datetime
    tokens_in: Optional[int] = Field(default=None, ge=0)
    tokens_out: Optional[int] = Field(default=None, ge=0)
    tokens_cached_in: Optional[int] = Field(default=None, ge=0)
    # Input tokens written to the prompt cache: also part of tokens_in, and never overlapping tokens_cached_in.
    tokens_cache_write: Optional[int] = Field(default=None, ge=0)
    service_tier: Optional[ServiceTier] = None  # None = not reported, priced as standard
    tokens_estimated: bool = False
    # Whether the call produced something used: a finished task, an accepted answer (UOC, §21.2). None = not reported.
    useful_output: Optional[bool] = None
    compute_seconds: Optional[float] = Field(default=None, ge=0)
    bytes_transferred: Optional[int] = Field(default=None, ge=0)
    storage_delta_bytes: Optional[int] = None
    # Facility Energy Reuse Factor (ISO/IEC 30134-6), 0–1, when the operator reports it (§22).
    energy_reuse_factor: Optional[float] = Field(default=None, ge=0, le=1)
    user_id: Optional[UUID] = None
    org_id: Optional[UUID] = None
    # Trace context of the span that made the AI call, when the caller uses OpenTelemetry (§11.3).
    otel_trace_id: Optional[str] = Field(default=None, pattern=r"^[0-9a-f]{32}$")
    otel_span_id: Optional[str] = Field(default=None, pattern=r"^[0-9a-f]{16}$")

    @model_validator(mode="after")
    def _cached_within_input(self) -> "UsageEvent":
        if self.tokens_cached_in and self.tokens_cached_in > (self.tokens_in or 0):
            raise ValueError("tokens_cached_in cannot exceed tokens_in")
        if self.tokens_cache_write and (self.tokens_cached_in or 0) + self.tokens_cache_write > (self.tokens_in or 0):
            raise ValueError("tokens_cached_in plus tokens_cache_write cannot exceed tokens_in")
        return self

    @property
    def total_tokens(self) -> Optional[int]:
        if self.tokens_in is None and self.tokens_out is None:
            return None
        return (self.tokens_in or 0) + (self.tokens_out or 0)


class EnrichedEvent(UsageEvent):
    job_sji: str
    cost_usd: Optional[float]
    energy_wh: float
    grid_intensity_g_per_kwh: float
    co2e_g: float
    water_ml: float
    # water_ml split: cooling water at the data center, and water used to generate its electricity.
    # None only on events recorded before methodology 0.2.
    water_onsite_ml: Optional[float] = None
    water_offsite_ml: Optional[float] = None
    # Heat from the operation's electricity; recovered is None unless the facility reports its ERF.
    heat_rejected_wh: Optional[float] = None
    heat_recovered_wh: Optional[float] = None
    particulate_mg: Optional[float] = None
    ewaste_mg: Optional[float] = None
    confidence_tier: ConfidenceTier
    indicator_code: str
    energy_source_code: str
    energy_mix_breakdown: Optional[Dict[str, float]] = None
    grid_style: GridStyle
    grid_majority_share_pct: Optional[float] = None
    grid_diversified: bool = False
    model_tier: str
    methodology_version: str
