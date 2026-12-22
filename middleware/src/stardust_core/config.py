"""Locate and load Stardust's versioned configuration (spec §8.4).

All factors live in ``schema/factors`` at the repo root, never in code. Paths can
be overridden with environment variables so a self-hosted Core can ship its own.
"""

from __future__ import annotations

import json
import os
from dataclasses import dataclass
from functools import lru_cache
from pathlib import Path
from typing import Any, Dict, Optional, Tuple
from uuid import UUID, uuid5, NAMESPACE_URL

from .auth import parse_auth_mode
from .fees import DEFAULT_FEE_PCT
from .store import default_database_path

_REPO_ROOT = Path(__file__).resolve().parents[3]

DEFAULT_METHODOLOGY = _REPO_ROOT / "schema" / "factors" / "methodology-v0.3.json"
DEFAULT_ESC = _REPO_ROOT / "schema" / "esc.json"
# Models GET /v1/recommendations may suggest testing.
DEFAULT_CANDIDATES = _REPO_ROOT / "schema" / "model-candidates.json"
# Generated from the spec (docs/tools/stardust_telemetry_sync.py export); names the spec version Core implements.
DEFAULT_SPEC_VERSION = _REPO_ROOT / "schema" / "spec-version.json"
DEFAULT_PRICING = _REPO_ROOT / "middleware" / "data" / "model_prices_and_context_window.json"
DEFAULT_PRICING_CACHE = _REPO_ROOT / "middleware" / "data" / "cache" / "model_prices_and_context_window.json"
DEFAULT_PRICING_URL = "https://raw.githubusercontent.com/BerriAI/litellm/{ref}/model_prices_and_context_window.json"
DEFAULT_DONATION_URL = "https://www.paypal.com/ncp/payment/BRVT8CAGDWN8J"
# The organization that self-registered installs (POST /v1/installs) belong to on a hosted Core.
DEFAULT_PUBLIC_ORG_ID = uuid5(NAMESPACE_URL, "https://aifore.org/stardust/public")


def parse_refresh(value: str) -> Optional[float]:
    """``STARDUST_PRICING_REFRESH``: "off" → None, "once" → 0, otherwise a positive number of hours."""
    v = value.strip().lower()
    if v in ("off", "none", "false", "0", ""):
        return None
    if v == "once":
        return 0.0
    hours = float(v)
    if hours <= 0:
        raise ValueError(f"STARDUST_PRICING_REFRESH must be off, once or a positive number of hours, got {value!r}")
    return hours


def parse_headers(value: str) -> Tuple[Tuple[str, str], ...]:
    """``STARDUST_OTLP_HEADERS``: "key=value,key2=value2", the same format as OTEL_EXPORTER_OTLP_HEADERS."""
    pairs = []
    for item in value.split(","):
        if "=" in item:
            k, v = item.split("=", 1)
            if k.strip():
                pairs.append((k.strip(), v.strip()))
    return tuple(pairs)


def parse_protocol(value: str) -> str:
    v = value.strip().lower()
    if v in ("http", "http/protobuf"):
        return "http/protobuf"
    if v == "grpc":
        return "grpc"
    raise ValueError(f"STARDUST_OTLP_PROTOCOL must be http/protobuf or grpc, got {value!r}")


def parse_signals(value: str) -> Tuple[str, ...]:
    signals = tuple(s.strip().lower() for s in value.split(",") if s.strip())
    unknown = set(signals) - {"traces", "metrics"}
    if unknown:
        raise ValueError(f"STARDUST_OTLP_SIGNALS supports traces and metrics, got {sorted(unknown)}")
    return signals


def _env(name: str, old_name: str, default: Any) -> Any:
    """A variable that was renamed: the new name wins, the old one still works."""
    return os.environ.get(name) or os.environ.get(old_name) or default


@dataclass(frozen=True)
class Settings:
    methodology_path: Path
    esc_path: Path
    pricing_path: Path
    donation_url: str
    admin_token: Optional[str]
    # None = never refresh pricing, 0 = refresh once at startup, >0 = every N hours.
    pricing_refresh_hours: Optional[float] = None
    pricing_url: str = DEFAULT_PRICING_URL
    pricing_ref: str = "main"
    pricing_cache_path: Optional[Path] = None
    # OTLP export: base endpoint (e.g. http://collector:4318 for HTTP, http://collector:4317 for gRPC); None = off.
    otlp_endpoint: Optional[str] = None
    otlp_headers: Tuple[Tuple[str, str], ...] = ()
    otlp_protocol: str = "http/protobuf"
    otlp_signals: Tuple[str, ...] = ("traces", "metrics")
    otlp_metrics_interval_s: float = 60.0
    # OTLP/gRPC receiver listen address (e.g. 0.0.0.0:4317); None = off. The HTTP receiver is always on.
    otlp_grpc_listen: Optional[str] = None
    # SQLite database file; None = in memory (tests). from_env defaults to the user data directory.
    database_path: Optional[str] = None
    # Delete events older than this many days (§14.1); None = keep forever.
    retention_days: Optional[int] = None
    # AIforE's disclosed tech operations fee on remediation orders, in percent (fees.py).
    tech_ops_fee_pct: float = DEFAULT_FEE_PCT
    tech_ops_min_fee_usd: float = 0.0
    # Monthly operating budget, so the fee report can show how much of it fees covered.
    operating_cost_monthly_usd: Optional[float] = None
    # Subscriber authentication on the read endpoints (auth.py): off, optional or required.
    subscriber_auth: str = "off"
    # Keys on ingestion (POST /v1/events, /v1/traces): off, optional or required (auth.py).
    ingest_auth: str = "off"
    # Keys on remediation (quotes, orders, order status): off, optional or required (auth.py).
    remediation_auth: str = "off"
    # POST /v1/installs: lets a browser extension install get its own user-level key (hosted Core).
    self_registration: bool = False
    public_org_id: UUID = DEFAULT_PUBLIC_ORG_ID
    # New installs allowed per client IP per hour, to slow down scripted sign-ups.
    registrations_per_ip_per_hour: int = 20
    # DCI provider footprint (footprint.py, intel/); None = off, and Core behaves as without it.
    footprint_path: Optional[Path] = None

    # GET /v1/efficiency and /v1/recommendations (efficiency.py); off = both answer 404.
    efficiency: bool = False
    candidates_path: Path = DEFAULT_CANDIDATES

    @classmethod
    def from_env(cls) -> "Settings":
        return cls(
            methodology_path=Path(os.environ.get("STARDUST_METHODOLOGY_FILE", DEFAULT_METHODOLOGY)),
            esc_path=Path(os.environ.get("STARDUST_ESC_FILE", DEFAULT_ESC)),
            pricing_path=Path(os.environ.get("STARDUST_PRICING_FILE", DEFAULT_PRICING)),
            donation_url=os.environ.get("STARDUST_DONATION_URL", DEFAULT_DONATION_URL),
            # Admin (provider vetting) endpoints are disabled unless a token is set.
            admin_token=os.environ.get("STARDUST_ADMIN_TOKEN") or None,
            pricing_refresh_hours=parse_refresh(os.environ.get("STARDUST_PRICING_REFRESH", "once")),
            pricing_url=os.environ.get("STARDUST_PRICING_URL", DEFAULT_PRICING_URL),
            pricing_ref=os.environ.get("STARDUST_PRICING_REF", "main"),
            pricing_cache_path=Path(os.environ.get("STARDUST_PRICING_CACHE", DEFAULT_PRICING_CACHE)),
            otlp_endpoint=os.environ.get("STARDUST_OTLP_ENDPOINT") or None,
            otlp_headers=parse_headers(os.environ.get("STARDUST_OTLP_HEADERS", "")),
            otlp_protocol=parse_protocol(os.environ.get("STARDUST_OTLP_PROTOCOL", "http/protobuf")),
            otlp_signals=parse_signals(os.environ.get("STARDUST_OTLP_SIGNALS", "traces,metrics")),
            otlp_metrics_interval_s=float(os.environ.get("STARDUST_OTLP_METRICS_INTERVAL", "60")),
            otlp_grpc_listen=os.environ.get("STARDUST_OTLP_GRPC_LISTEN") or None,
            database_path=os.environ.get("STARDUST_DATABASE_PATH") or str(default_database_path()),
            retention_days=int(os.environ["STARDUST_RETENTION_DAYS"]) if os.environ.get("STARDUST_RETENTION_DAYS") else None,
            tech_ops_fee_pct=float(_env("STARDUST_TECH_OPS_FEE_PCT", "STARDUST_BROKER_FEE_PCT", DEFAULT_FEE_PCT)),
            tech_ops_min_fee_usd=float(_env("STARDUST_TECH_OPS_MIN_FEE_USD", "STARDUST_BROKER_MIN_FEE_USD", "0")),
            operating_cost_monthly_usd=(
                float(os.environ["STARDUST_OPERATING_COST_MONTHLY_USD"])
                if os.environ.get("STARDUST_OPERATING_COST_MONTHLY_USD") else None
            ),
            subscriber_auth=parse_auth_mode(os.environ.get("STARDUST_SUBSCRIBER_AUTH", "off")),
            ingest_auth=parse_auth_mode(os.environ.get("STARDUST_INGEST_AUTH", "off"), "STARDUST_INGEST_AUTH"),
            remediation_auth=parse_auth_mode(os.environ.get("STARDUST_REMEDIATION_AUTH", "off"),
                                             "STARDUST_REMEDIATION_AUTH"),
            self_registration=os.environ.get("STARDUST_SELF_REGISTRATION", "off").strip().lower()
            in ("on", "true", "1", "yes"),
            public_org_id=UUID(os.environ["STARDUST_PUBLIC_ORG_ID"]) if os.environ.get("STARDUST_PUBLIC_ORG_ID")
            else DEFAULT_PUBLIC_ORG_ID,
            registrations_per_ip_per_hour=int(os.environ.get("STARDUST_REGISTRATIONS_PER_IP_PER_HOUR", "20")),
            footprint_path=Path(os.environ["STARDUST_FOOTPRINT_FILE"]) if os.environ.get("STARDUST_FOOTPRINT_FILE")
            else None,
            efficiency=os.environ.get("STARDUST_EFFICIENCY", "off").strip().lower() in ("on", "true", "1", "yes"),
        )


def load_json(path: Path) -> Dict[str, Any]:
    with open(path, encoding="utf-8") as f:
        return json.load(f)


@lru_cache(maxsize=8)
def load_methodology(path: Path = DEFAULT_METHODOLOGY) -> Dict[str, Any]:
    return load_json(path)


@lru_cache(maxsize=1)
def load_spec_version(path: Path = DEFAULT_SPEC_VERSION) -> str:
    """The product spec version Core implements (e.g. "1.4"), separate from the methodology version."""
    return load_json(path)["spec_version"]
