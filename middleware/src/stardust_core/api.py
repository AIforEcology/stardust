"""Stardust Core HTTP API.

Run with ``uvicorn stardust_core.main:app``. Data is kept in a SQLite file (see
docs/architecture/database.md); STARDUST_DATABASE_PATH chooses where.
"""

from __future__ import annotations

import asyncio
import hmac
import logging
import os
import threading
import time
from collections import defaultdict, deque
from contextlib import asynccontextmanager
from datetime import datetime, timedelta, timezone
from typing import Deque, Dict, List, Optional, Tuple
from uuid import UUID, uuid4

import httpx
from fastapi import Depends, FastAPI, Header, HTTPException, Query, Request, Response
from fastapi.responses import JSONResponse
from opentelemetry.sdk.metrics.export import MetricReader
from opentelemetry.sdk.trace.export import SpanExporter
from pydantic import BaseModel, Field

from . import auth, efficiency, indicator
from .auth import AuthError, Principal
from .broker import Broker, BrokerError
from . import __version__
from .config import Settings, load_json, load_methodology, load_spec_version
from .footprint import apply_footprint, load_footprint
from .methodology import Methodology
from .models import EnrichedEvent, UsageEvent
from .otel import (
    MAX_BODY_BYTES,
    OtlpDecodeError,
    OtlpSpan,
    build_telemetry,
    decode_request,
    encode_response,
    span_to_event,
    start_grpc_receiver,
)
from .fees import FeePolicy, coverage
from .pricing_refresh import PricingRefresher, load_initial
from .store import Store

log = logging.getLogger("stardust_core")
if not log.handlers:
    # uvicorn only configures its own loggers; make Core's (e.g. pricing refresh) visible too.
    _handler = logging.StreamHandler()
    _handler.setFormatter(logging.Formatter("%(levelname)s:     [%(name)s] %(message)s"))
    log.addHandler(_handler)
    log.setLevel(logging.INFO)

# How often the retention purge and expired-quote cleanup run.
MAINTENANCE_INTERVAL_S = 6 * 3600


# Stargrain clients that register installs (docs/architecture/native-clients.md §8.1). The client
# is recorded in the key's label so operators can tell installs apart; it grants nothing.
INSTALL_CLIENTS = ("browser-extension", "desktop", "cli", "android", "ios")


class InstallRequest(BaseModel):
    """Optional body of POST /v1/installs. Without it, the install is a browser extension (the
    extension sends no body)."""
    client: Optional[str] = Field(default=None, max_length=40)


def install_label(client: Optional[str]) -> str:
    if client is None:
        return "browser-extension install"
    return f"{client} install" if client in INSTALL_CLIENTS else "other client install"


class QuoteRequest(BaseModel):
    co2e_g: float = Field(gt=0)
    tier_preference: Optional[List[str]] = None


class OrderRequest(BaseModel):
    quote_id: UUID
    # Needed without a key. With one, the order is recorded under the key's organization and user,
    # and this defaults to the key's user (or organization) id.
    subscriber_id: Optional[str] = Field(default=None, min_length=1)
    payment_ref: Optional[str] = None


class DonationRequest(BaseModel):
    amount_usd: Optional[float] = Field(default=None, gt=0)


class AddProviderRequest(BaseModel):
    base_url: str


class ApproveRequest(BaseModel):
    tier: str
    # A test provider that only sandbox keys can reach (never live subscribers).
    sandbox: bool = False


class CreateKeyRequest(BaseModel):
    org_id: UUID
    # Set to limit the key to one user's events within the organization.
    user_id: Optional[UUID] = None
    scopes: List[str] = Field(default_factory=lambda: [auth.REPORTING_READ])
    label: Optional[str] = Field(default=None, max_length=200)
    # A developer test key: its events, quotes and orders are kept apart from live data.
    sandbox: bool = False


def create_app(
    settings: Optional[Settings] = None,
    http: Optional[httpx.AsyncClient] = None,
    span_exporter: Optional[SpanExporter] = None,
    metric_reader: Optional[MetricReader] = None,
) -> FastAPI:
    """``span_exporter`` / ``metric_reader`` replace the OTLP exporters (tests pass in-memory ones)."""
    settings = settings or Settings.from_env()
    cfg = load_methodology(settings.methodology_path)
    if settings.footprint_path is not None:
        # Raises FootprintError on a bad file: Core refuses to start rather than serve wrong numbers.
        cfg = apply_footprint(cfg, load_footprint(settings.footprint_path),
                              load_json(settings.esc_path)["codes"].keys())
        log.info("Footprint %s loaded: methodology %s", settings.footprint_path, cfg["version"])
    engine = Methodology(cfg, load_initial(settings.pricing_path, settings.pricing_cache_path))
    spec_version = load_spec_version()
    store = Store(settings.database_path or ":memory:")
    log.info("Database: %s", store.path)
    # Sync endpoints run in a thread pool and gRPC on the event loop; keep check-enrich-insert atomic
    # so a retried event (SDK, extension or OTel collector) is enriched and counted once.
    lock = threading.Lock()

    telemetry = build_telemetry(
        version=engine.version,
        endpoint=settings.otlp_endpoint,
        protocol=settings.otlp_protocol,
        headers=dict(settings.otlp_headers),
        signals=settings.otlp_signals,
        metrics_interval_s=settings.otlp_metrics_interval_s,
        span_exporter=span_exporter,
        metric_reader=metric_reader,
        spec_version=spec_version,
    )

    def record(event: UsageEvent, sandbox: bool = False) -> Tuple[EnrichedEvent, bool]:
        """Enrich, store and export an event. Returns (enriched, is_new).

        Sandbox events (sent with a sandbox key) are stored flagged and never exported, so they stay out
        of live totals, dashboards and metrics."""
        with lock:
            existing = store.get_event(event.event_id)
            if existing is not None:
                return existing, False
            enriched = engine.enrich(event)
            store.insert_event(enriched, sandbox=sandbox)
        if not sandbox:
            telemetry.record(enriched)
        return enriched, True

    async def run_maintenance() -> None:
        """Retention purge (§14.1) and expired-quote cleanup: at startup, then every few hours."""
        while True:
            try:
                if settings.retention_days is not None:
                    purged = store.purge_events_before(store.retention_cutoff(settings.retention_days))
                    if purged:
                        log.info("Retention: deleted %d events older than %d days", purged, settings.retention_days)
                store.purge_expired_quotes()
            except Exception:  # noqa: BLE001 - maintenance must never take Core down
                log.exception("Database maintenance failed")
            await asyncio.sleep(MAINTENANCE_INTERVAL_S)

    def ingest_spans(spans: List[OtlpSpan], caller: Optional[Principal] = None) -> Tuple[int, str]:
        """Shared by the HTTP and gRPC receivers. Returns (rejected spans, error message)."""
        rejected, errors = 0, []
        for span in spans:
            try:
                event = span_to_event(span)
                if event is not None:
                    event = pinned(event, caller)
            except (ValueError, AuthError) as e:
                rejected += 1
                errors.append(f"{span.name or span.span_id}: {str(e).splitlines()[0]}")
                continue
            if event is not None:
                record(event, sandbox=bool(caller and caller.sandbox))
        return rejected, "; ".join(errors[:5])

    def grpc_ingest(spans: List[OtlpSpan]) -> Tuple[int, str]:
        # The gRPC receiver doesn't carry keys yet, so it can't accept spans when keys are required.
        if settings.ingest_auth == "required":
            return len(spans), "API keys are required for ingestion; use OTLP/HTTP /v1/traces with a key"
        return ingest_spans(spans)

    owned_http = http is None
    client = http or httpx.AsyncClient()
    # Validates the rate at startup: a bad STARDUST_TECH_OPS_FEE_PCT stops Core rather than mis-charging.
    fees = FeePolicy(settings.tech_ops_fee_pct, settings.tech_ops_min_fee_usd)
    broker = Broker(client, store, fees)
    refresher = PricingRefresher(
        get_table=lambda: engine.pricing,
        set_table=lambda t: setattr(engine, "pricing", t),
        http=client,
        url=settings.pricing_url.format(ref=settings.pricing_ref),
        cache_path=settings.pricing_cache_path,
    )

    @asynccontextmanager
    async def lifespan(app: FastAPI):
        grpc_server = None
        if settings.otlp_grpc_listen:
            grpc_server, app.state.otlp_grpc_port = await start_grpc_receiver(settings.otlp_grpc_listen, grpc_ingest)
        maintenance = asyncio.create_task(run_maintenance())
        task = None
        if settings.pricing_refresh_hours is not None:
            task = asyncio.create_task(refresher.run(settings.pricing_refresh_hours))
        else:
            refresher.status["schedule"] = "off"
        yield
        maintenance.cancel()
        if task:
            task.cancel()
            try:
                await task
            except asyncio.CancelledError:
                pass
        if grpc_server:
            await grpc_server.stop(grace=2)
        if owned_http:
            await client.aclose()
        telemetry.shutdown()
        store.close()

    app = FastAPI(title="Stardust Core", version=__version__, lifespan=lifespan)
    app.state.engine, app.state.broker, app.state.store = engine, broker, store
    app.state.pricing_refresher = refresher
    app.state.otlp_grpc_port = None

    @app.exception_handler(AuthError)
    async def auth_error(_: Request, e: AuthError) -> Response:
        # §23.7 reason codes; 401s tell the client how to authenticate.
        headers = {"WWW-Authenticate": "Bearer"} if e.status == 401 else None
        return JSONResponse({"detail": e.message, "reason": e.reason, **e.extra}, status_code=e.status, headers=headers)

    def require_admin(x_stardust_admin_token: Optional[str] = Header(default=None)) -> None:
        if not settings.admin_token:
            raise HTTPException(403, "admin endpoints are disabled (STARDUST_ADMIN_TOKEN not set)")
        if not x_stardust_admin_token or not hmac.compare_digest(x_stardust_admin_token, settings.admin_token):
            raise HTTPException(401, "invalid admin token")

    def resolve(authorization: Optional[str], mode: str) -> Optional[Principal]:
        """The caller's key under an auth mode (auth.py). None means "serve as before"."""
        if mode == "off":
            return None
        key = auth.bearer(authorization)
        if key is None:
            if mode == "required":
                raise AuthError(401, "unauthorized", "an API key is required (Authorization: Bearer <key>)")
            return None
        key_id = auth.split_key(key)
        stored = store.load_api_key(key_id) if key_id else None
        if stored is None or not auth.matches(key, stored["key_hash"]):
            raise AuthError(401, "unauthorized", "invalid API key")
        if stored["revoked_at"]:
            # Checked after the hash, so only the key's holder learns it was revoked. Clients
            # that self-register (the browser extension) must not register again on this.
            raise AuthError(401, "unauthorized", "this API key was revoked", {"key_revoked": True})
        return Principal(key_id=stored["key_id"], org_id=UUID(stored["org_id"]),
                         user_id=UUID(stored["user_id"]) if stored["user_id"] else None,
                         scopes=frozenset(stored["scopes"]), sandbox=bool(stored.get("sandbox")))

    def principal(authorization: Optional[str] = Header(default=None)) -> Optional[Principal]:
        """Read endpoints, per STARDUST_SUBSCRIBER_AUTH."""
        return resolve(authorization, settings.subscriber_auth)

    def writer(authorization: Optional[str] = Header(default=None)) -> Optional[Principal]:
        """Ingestion endpoints, per STARDUST_INGEST_AUTH."""
        return resolve(authorization, settings.ingest_auth)

    def remediator(authorization: Optional[str] = Header(default=None)) -> Optional[Principal]:
        """Remediation endpoints, per STARDUST_REMEDIATION_AUTH."""
        return resolve(authorization, settings.remediation_auth)

    def sandboxed(caller: Optional[Principal]) -> bool:
        return bool(caller and caller.sandbox)

    def pinned(event: UsageEvent, caller: Optional[Principal]) -> UsageEvent:
        user_id, org_id = auth.pin(caller, event.user_id, event.org_id)
        if (user_id, org_id) == (event.user_id, event.org_id):
            return event
        return event.model_copy(update={"user_id": user_id, "org_id": org_id})

    # Sliding one-hour window of registrations per client IP (in memory; one Core instance).
    registrations: Dict[str, Deque[float]] = defaultdict(deque)

    def reporting(principal: Optional[Principal], user_id: Optional[UUID],
                  org_id: Optional[UUID]) -> Tuple[Optional[UUID], Optional[UUID]]:
        return auth.narrow(principal, auth.REPORTING_READ, user_id, org_id)

    # --- metering -------------------------------------------------------------

    @app.get("/healthz")
    def healthz() -> dict:
        body = {
            "ok": True,
            "spec_version": spec_version,
            "methodology_version": engine.version,
            "priced_models": len(engine.pricing),
            "otlp_export": {
                "endpoint": settings.otlp_endpoint,
                "protocol": settings.otlp_protocol,
                "signals": list(settings.otlp_signals),
            } if settings.otlp_endpoint else None,
            "otlp_grpc_receiver": settings.otlp_grpc_listen,
            "subscriber_auth": settings.subscriber_auth,
            "ingest_auth": settings.ingest_auth,
            "remediation_auth": settings.remediation_auth,
            "self_registration": settings.self_registration,
            "providers": {
                "live": sum(1 for p in broker.providers.values() if p.listed and not p.sandbox),
                "sandbox": sum(1 for p in broker.providers.values() if p.listed and p.sandbox),
            },
            "database": store.stats(),
            # The deployed commit (short SHA), set at build time by deploy/auto-deploy.sh (deploy/README.md).
            "commit": os.environ.get("STARDUST_COMMIT") or "unknown",
        }
        if settings.efficiency:
            body["efficiency"] = True
        if "footprint" in cfg:
            body["footprint"] = {
                "file": str(settings.footprint_path),
                "dci_version": cfg["footprint"].get("dci_version"),
                "as_of": cfg["footprint"].get("as_of"),
                "providers": {p: g for p, g in cfg["provider_default_grid"].items() if g.startswith("fp:")},
            }
        return body

    @app.get("/v1/auth/principal")
    def whoami(caller: Optional[Principal] = Depends(principal)) -> dict:
        """The organization, user and scopes a key grants, for services acting on a subscriber's
        behalf (the MCP servers, docs/architecture/mcp.md). Refused when subscriber auth is off,
        because every read would then be unscoped."""
        if settings.subscriber_auth == "off":
            raise AuthError(404, "not_found", "subscriber auth is off (STARDUST_SUBSCRIBER_AUTH)")
        if caller is None:
            raise AuthError(401, "unauthorized", "an API key is required (Authorization: Bearer <key>)")
        body = {"key_id": caller.key_id, "org_id": str(caller.org_id),
                "user_id": str(caller.user_id) if caller.user_id else None, "scopes": sorted(caller.scopes)}
        if caller.sandbox:
            body["sandbox"] = True
        return body

    @app.get("/v1/pricing/status")
    def pricing_status() -> dict:
        return refresher.status

    @app.get("/v1/methodology")
    def methodology() -> dict:
        """The exact factor set in use, so every figure is traceable (§15 auditability)."""
        return cfg

    @app.post("/v1/events", response_model=EnrichedEvent)
    def ingest(event: UsageEvent, caller: Optional[Principal] = Depends(writer)):
        enriched, _ = record(pinned(event, caller), sandbox=sandboxed(caller))
        if sandboxed(caller):
            # Said plainly, so a developer can see their test data is kept apart.
            return JSONResponse({**enriched.model_dump(mode="json"), "sandbox": True})
        return enriched

    @app.post("/v1/installs")
    def register_install(request: Request, body: Optional[InstallRequest] = None) -> dict:
        """Give a new Stargrain client install its own key (hosted Core, STARDUST_SELF_REGISTRATION).

        The optional body names the client ({"client": "desktop"}), recorded in the key's label;
        without one it is a browser extension.

        The server picks the user id, so an install can never claim someone else's. The key is
        user-level in the public organization, with reporting.read and ingest.write: it can send its
        own usage and read its own totals, nothing else. Shown once; Core keeps only its hash.
        """
        if not settings.self_registration:
            raise AuthError(404, "not_found", "self-registration is off (STARDUST_SELF_REGISTRATION)")
        ip = request.client.host if request.client else "unknown"
        now, window = time.monotonic(), registrations[ip]
        while window and now - window[0] > 3600:
            window.popleft()
        if len(window) >= settings.registrations_per_ip_per_hour:
            return JSONResponse({"detail": "too many registrations from this address; try later",
                                 "reason": "rate_limited"}, status_code=429, headers={"Retry-After": "3600"})
        window.append(now)
        user_id = uuid4()
        key_id, key, key_hash = auth.new_key()
        scopes = sorted({auth.REPORTING_READ, auth.INGEST_WRITE})
        label = install_label(body.client if body else None)
        store.save_api_key(key_id, key_hash, settings.public_org_id, user_id, scopes, label,
                           datetime.now(timezone.utc))
        log.info("Registered %s %s (key %s)", label, user_id, key_id)
        return {"key": key, "key_id": key_id, "user_id": str(user_id), "org_id": str(settings.public_org_id),
                "scopes": scopes}

    @app.post("/v1/traces")
    async def otlp_traces(request: Request) -> Response:
        """OTLP/HTTP trace receiver (§11.3): GenAI spans become Stardust events; other spans are ignored."""
        content_type = request.headers.get("content-type", "application/x-protobuf")
        body = await request.body()
        if len(body) > MAX_BODY_BYTES:
            raise HTTPException(413, "payload too large")
        try:
            spans = decode_request(body, content_type, request.headers.get("content-encoding", ""))
        except OtlpDecodeError as e:
            raise HTTPException(400, str(e))

        caller = writer(request.headers.get("authorization"))
        rejected, message = ingest_spans(spans, caller)
        payload, media_type = encode_response(content_type, rejected, message)
        return Response(content=payload, media_type=media_type)

    @app.get("/v1/events", response_model=List[EnrichedEvent])
    def recent(user_id: Optional[UUID] = None, limit: int = Query(50, ge=1, le=1000),
               caller: Optional[Principal] = Depends(principal)) -> List[EnrichedEvent]:
        user_id, org_id = reporting(caller, user_id, None)
        return store.recent_events(user_id=user_id, org_id=org_id, limit=limit, sandbox=sandboxed(caller))

    @app.get("/v1/summary")
    def summary(user_id: Optional[UUID] = None, org_id: Optional[UUID] = None,
                since: Optional[datetime] = None, until: Optional[datetime] = None,
                caller: Optional[Principal] = Depends(principal)) -> dict:
        """Totals for a user, an org, or everything, optionally within [since, until)."""
        user_id, org_id = reporting(caller, user_id, org_id)
        a = store.aggregate(user_id=user_id, org_id=org_id, since=since, until=until, sandbox=sandboxed(caller))
        body = {
            "events": a.events,
            "tokens_in": a.tokens_in,
            "tokens_out": a.tokens_out,
            "tokens_cached_in": a.tokens_cached_in,
            "cost_usd": a.cost_usd,
            "cost_unknown_events": a.events - a.cost_known_events,
            "energy_wh": a.energy_wh,
            "co2e_g": a.co2e_g,
            "water_ml": a.water_ml,
            "water_onsite_ml": a.water_onsite_ml,
            "water_offsite_ml": a.water_offsite_ml,
            # Water from events recorded before the split (methodology 0.2).
            "water_unsplit_ml": max(a.water_ml - a.water_onsite_ml - a.water_offsite_ml, 0.0),
            "heat_rejected_wh": a.heat_rejected_wh,
            "heat_recovered_wh": a.heat_recovered_wh,
            "heat_recovered_events": a.heat_recovered_events,
            "indicator_code": indicator.aggregate_code_from_totals(
                a.co2e_g, a.events, a.tokens_in + a.tokens_out, a.cost_usd, a.cost_known_events, cfg["indicator"]
            ),
            "methodology_version": engine.version,
        }
        if sandboxed(caller):
            body["sandbox"] = True  # these totals are the key's sandbox test data only
        return body

    @app.get("/v1/summary/daily")
    def summary_daily(user_id: Optional[UUID] = None, org_id: Optional[UUID] = None,
                      since: Optional[datetime] = None, until: Optional[datetime] = None,
                      caller: Optional[Principal] = Depends(principal)) -> dict:
        """Per-day (UTC) totals for trend charts (§6.3)."""
        user_id, org_id = reporting(caller, user_id, org_id)
        body: dict = {"days": store.daily(user_id=user_id, org_id=org_id, since=since, until=until,
                                          sandbox=sandboxed(caller))}
        if sandboxed(caller):
            body["sandbox"] = True
        return body

    # --- efficiency (§21) ------------------------------------------------------

    candidates = load_json(settings.candidates_path)["providers"] if settings.efficiency else {}

    def usage_periods(group: str, days: int, scope: dict, **kw) -> Tuple[dict, List[dict], List[dict]]:
        """Usage for the last ``days`` days, and for the same length of time before that."""
        until = datetime.now(timezone.utc)
        since, before = until - timedelta(days=days), until - timedelta(days=2 * days)
        period = {"days": days, "since": since.isoformat(), "until": until.isoformat()}
        return (period, store.usage_by(group, since=since, until=until, **scope, **kw),
                store.usage_by(group, since=before, until=since, **scope, **kw))

    def efficiency_scope(caller: Optional[Principal], user_id: Optional[UUID], org_id: Optional[UUID]) -> dict:
        if not settings.efficiency:
            raise AuthError(404, "not_found", "efficiency figures are off (STARDUST_EFFICIENCY)")
        user_id, org_id = reporting(caller, user_id, org_id)
        return {"user_id": user_id, "org_id": org_id, "sandbox": sandboxed(caller)}

    @app.get("/v1/efficiency")
    def efficiency_figures(user_id: Optional[UUID] = None, org_id: Optional[UUID] = None,
                           days: int = Query(30, ge=1, le=365),
                           caller: Optional[Principal] = Depends(principal)) -> dict:
        """Cost, energy and CO₂e per call and per 1,000 tokens, by model and by day (UTC)."""
        scope = efficiency_scope(caller, user_id, org_id)
        period, current, previous = usage_periods("model", days, scope)
        daily = store.usage_by("day", since=datetime.fromisoformat(period["since"]),
                               until=datetime.fromisoformat(period["until"]), **scope)
        body = {"period": period, "models": efficiency.by_model(current, previous, engine),
                "days": [{"day": g["day"], **efficiency.figures(g)} for g in daily],
                "notes": efficiency.NOTES, "methodology_version": engine.version}
        if scope["sandbox"]:
            body["sandbox"] = True
        return body

    @app.get("/v1/recommendations")
    def recommendations(user_id: Optional[UUID] = None, org_id: Optional[UUID] = None,
                        days: int = Query(30, ge=1, le=365),
                        caller: Optional[Principal] = Depends(principal)) -> dict:
        """Suggestions Core has evidence for: models worth testing, caching to check, rising cost per call."""
        scope = efficiency_scope(caller, user_id, org_id)
        period, current, previous = usage_periods("model", days, scope, reported_tokens_only=True)
        body = {"period": period, "minimum_calls": efficiency.MIN_CALLS,
                "recommendations": efficiency.recommend(current, previous, engine, candidates,
                                                        datetime.now(timezone.utc).date()),
                "notes": efficiency.NOTES, "methodology_version": engine.version}
        if scope["sandbox"]:
            body["sandbox"] = True
        return body

    # --- Subscriber API (§10.3) -----------------------------------------------

    # With a key (STARDUST_REMEDIATION_AUTH), quotes and orders need remediation.write and belong to the
    # key's organization; a sandbox key only ever reaches sandbox providers, a live key only live ones.

    @app.post("/v1/remediation/quotes")
    async def request_quote(req: QuoteRequest, caller: Optional[Principal] = Depends(remediator)) -> dict:
        if caller is not None:
            auth.require_any(caller, auth.REMEDIATION_WRITE)
        try:
            quotes = await broker.request_quote(req.co2e_g, req.tier_preference, sandbox=sandboxed(caller),
                                                org_id=str(caller.org_id) if caller else None)
        except BrokerError as e:
            raise HTTPException(400, str(e))
        return {"quotes": [q.__dict__ for q in quotes]}

    @app.post("/v1/remediation/orders")
    async def submit_order(req: OrderRequest, caller: Optional[Principal] = Depends(remediator)) -> dict:
        if caller is not None:
            auth.require_any(caller, auth.REMEDIATION_WRITE)
            subscriber_id = req.subscriber_id or str(caller.user_id or caller.org_id)
        elif req.subscriber_id:
            subscriber_id = req.subscriber_id
        else:
            raise HTTPException(422, "subscriber_id is required without an API key")
        try:
            order = await broker.submit_remediation_order(
                req.quote_id, subscriber_id, req.payment_ref, sandbox=sandboxed(caller),
                org_id=str(caller.org_id) if caller else None,
                user_id=str(caller.user_id) if caller and caller.user_id else None)
        except BrokerError as e:
            raise HTTPException(400, str(e))
        return order.view()

    @app.get("/v1/remediation/orders/{order_id}")
    async def order_status(order_id: UUID, caller: Optional[Principal] = Depends(remediator)) -> dict:
        owner = None
        if caller is not None:
            auth.require_any(caller, auth.REPORTING_READ, auth.REMEDIATION_WRITE)
            owner = (str(caller.org_id), str(caller.user_id) if caller.user_id else None, caller.sandbox)
        try:
            return (await broker.get_fulfillment_status(order_id, owner=owner)).view()
        except BrokerError as e:
            raise HTTPException(404, str(e))

    @app.post("/v1/donations")
    def request_donation(_: DonationRequest) -> dict:
        # §18.2: Stardust never processes donations; it links out to AIforE's own channel.
        return {
            "recipient": "AIforE",
            "donation_url": settings.donation_url,
            "note": "A donation supports AIforE and the open standard. It is not an offset purchase.",
        }

    # --- provider vetting (admin, §10.6) --------------------------------------

    @app.get("/v1/fees/terms")
    @app.get("/v1/broker/terms", include_in_schema=False)  # old path, kept for existing clients
    def fee_terms() -> dict:
        """The tech operations fee, disclosed publicly so subscribers can show it to their users."""
        return fees.terms()

    @app.get("/v1/providers")
    def list_providers() -> dict:
        """Approved live providers. Sandbox test providers aren't listed publicly."""
        return {"providers": [p.__dict__ for p in broker.providers.values() if p.listed and not p.sandbox]}

    @app.post("/v1/admin/providers", dependencies=[Depends(require_admin)])
    async def add_provider(req: AddProviderRequest) -> dict:
        try:
            return (await broker.add_provider(req.base_url)).__dict__
        except (BrokerError, httpx.HTTPError, KeyError) as e:
            raise HTTPException(400, f"could not register provider: {e}")

    @app.post("/v1/admin/providers/{provider_id}/approve", dependencies=[Depends(require_admin)])
    def approve(provider_id: str, req: ApproveRequest) -> dict:
        try:
            return broker.approve(provider_id, req.tier, req.sandbox).__dict__
        except BrokerError as e:
            raise HTTPException(400, str(e))

    @app.post("/v1/admin/providers/{provider_id}/delist", dependencies=[Depends(require_admin)])
    def delist(provider_id: str) -> dict:
        try:
            return broker.delist(provider_id).__dict__
        except BrokerError as e:
            raise HTTPException(404, str(e))

    @app.get("/v1/admin/fees", dependencies=[Depends(require_admin)])
    @app.get("/v1/admin/broker/fees", dependencies=[Depends(require_admin)], include_in_schema=False)  # old path
    def fee_report(since: Optional[datetime] = None, until: Optional[datetime] = None) -> dict:
        """Fees collected, provider payouts and (with a budget set) operating-cost coverage.
        Defaults to the current calendar month (UTC)."""
        now = datetime.now(timezone.utc)
        start = since or now.replace(day=1, hour=0, minute=0, second=0, microsecond=0)
        end = until or now
        by_status = store.fee_totals(start, end)
        # Money is committed for orders that were placed and haven't failed.
        live = [v for k, v in by_status.items() if k != "failed"]
        fees_usd = round(sum(v["fees_usd"] for v in live), 6)
        report = {
            "period": {"since": start.isoformat(), "until": end.isoformat()},
            "fee_policy": fees.terms(),
            "orders": sum(v["orders"] for v in live),
            "provider_payouts_usd": round(sum(v["provider_payouts_usd"] for v in live), 6),
            "fees_usd": fees_usd,
            "total_billed_usd": round(sum(v["total_billed_usd"] for v in live), 6),
            "failed_orders": by_status.get("failed", {}).get("orders", 0),
            "by_status": by_status,
            "operating_cost_usd": None,
            "coverage_pct": None,
        }
        if settings.operating_cost_monthly_usd is not None:
            days = max((end - start).total_seconds() / 86400, 0)
            report.update(coverage(fees_usd, settings.operating_cost_monthly_usd, days))
        return report

    @app.delete("/v1/admin/users/{user_id}/events", dependencies=[Depends(require_admin)])
    def delete_user_events(user_id: UUID) -> dict:
        """Erase one user's events (§14.1 deletion controls)."""
        with lock:
            deleted = store.delete_user_events(user_id)
        log.info("Deleted %d events for a user on admin request", deleted)
        return {"deleted": deleted}

    # --- subscriber API keys (admin, auth.py) ------------------------------------

    @app.post("/v1/admin/keys", dependencies=[Depends(require_admin)])
    def create_key(req: CreateKeyRequest) -> dict:
        """Issue a key. The response is the only time the key itself is shown; store it safely."""
        try:
            scopes = auth.validate_scopes(req.scopes)
        except ValueError as e:
            raise HTTPException(400, str(e))
        key_id, key, key_hash = auth.new_key()
        store.save_api_key(key_id, key_hash, req.org_id, req.user_id, sorted(scopes), req.label,
                           datetime.now(timezone.utc), sandbox=req.sandbox)
        log.info("Issued %sAPI key %s for org %s", "sandbox " if req.sandbox else "", key_id, req.org_id)
        record = store.load_api_key(key_id)
        record.pop("key_hash")
        return {"key": key, **record}

    @app.get("/v1/admin/keys", dependencies=[Depends(require_admin)])
    def list_keys(org_id: Optional[UUID] = None) -> dict:
        return {"keys": store.list_api_keys(org_id)}

    @app.post("/v1/admin/keys/{key_id}/revoke", dependencies=[Depends(require_admin)])
    def revoke_key(key_id: str) -> dict:
        revoked = store.revoke_api_key(key_id, datetime.now(timezone.utc))
        if revoked is None:
            raise HTTPException(404, "no such key")
        log.info("Revoked API key %s", key_id)
        return revoked

    @app.post("/v1/admin/pricing/refresh", dependencies=[Depends(require_admin)])
    async def refresh_pricing() -> dict:
        return await refresher.refresh_once()

    return app

