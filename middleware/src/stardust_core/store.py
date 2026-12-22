"""Persistent storage for Stardust Core: SQLite (spec §9.3, §14.1, §15).

One file, no server, no dependencies beyond Python's standard library. WAL mode lets
reads run alongside the single writer. The SQL is deliberately plain (no SQLite-only
syntax beyond the PRAGMAs and ``?`` placeholders) so a PostgreSQL implementation of the
same class can follow when the hosted multi-tenant Core needs several writers.

Each table keeps its record as JSON (the source of truth, so the model can grow without a
migration) plus the columns that queries filter, sort or aggregate on.
"""

from __future__ import annotations

import json
import logging
import sqlite3
import threading
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any, Dict, Iterator, List, Optional, Tuple, Union
from uuid import UUID

from .models import EnrichedEvent

log = logging.getLogger(__name__)

# Bump when adding a migration; migrations run in order on open.
SCHEMA_VERSION = 6

_MIGRATIONS: List[str] = [
    # v1
    """
    CREATE TABLE events (
        event_id        TEXT PRIMARY KEY,
        ts              TEXT NOT NULL,      -- UTC ISO 8601, sortable
        user_id         TEXT,
        org_id          TEXT,
        source_layer    TEXT NOT NULL,
        provider        TEXT NOT NULL,
        model           TEXT NOT NULL,
        region          TEXT,
        tokens_in       INTEGER,
        tokens_out      INTEGER,
        tokens_cached_in INTEGER,
        cost_usd        REAL,               -- NULL when the price is unknown
        energy_wh       REAL NOT NULL,
        co2e_g          REAL NOT NULL,
        water_ml        REAL NOT NULL,
        confidence_tier TEXT NOT NULL,
        indicator_code  TEXT NOT NULL,
        data            TEXT NOT NULL       -- the full EnrichedEvent as JSON
    );
    CREATE INDEX events_ts ON events (ts);
    CREATE INDEX events_user_ts ON events (user_id, ts);
    CREATE INDEX events_org_ts ON events (org_id, ts);

    CREATE TABLE providers (
        provider_id TEXT PRIMARY KEY,
        status      TEXT NOT NULL,
        data        TEXT NOT NULL
    );

    CREATE TABLE quotes (
        quote_id   TEXT PRIMARY KEY,
        expires_at TEXT NOT NULL,
        data       TEXT NOT NULL
    );
    CREATE INDEX quotes_expires ON quotes (expires_at);

    CREATE TABLE orders (
        order_id      TEXT PRIMARY KEY,
        subscriber_id TEXT NOT NULL,
        status        TEXT NOT NULL,
        created_at    TEXT NOT NULL,
        data          TEXT NOT NULL
    );
    CREATE INDEX orders_subscriber ON orders (subscriber_id, created_at);
    """,
    # v2: tech operations fees (fees.py), as columns so fee reports are plain SQL
    """
    ALTER TABLE orders ADD COLUMN provider_price_usd REAL;
    ALTER TABLE orders ADD COLUMN fee_usd REAL;
    ALTER TABLE orders ADD COLUMN total_usd REAL;
    CREATE INDEX orders_created ON orders (created_at);
    """,
    # v3: water split and heat (spec v1.2 §22). Older events keep NULL in the water split and
    # heat recovered; heat rejected is back-filled because it equals their energy.
    """
    ALTER TABLE events ADD COLUMN water_onsite_ml REAL;
    ALTER TABLE events ADD COLUMN water_offsite_ml REAL;
    ALTER TABLE events ADD COLUMN heat_rejected_wh REAL;
    ALTER TABLE events ADD COLUMN heat_recovered_wh REAL;
    UPDATE events SET heat_rejected_wh = energy_wh;
    """,
    # v4: subscriber API keys (auth.py, spec §23.6). Only a hash of each key is stored.
    """
    CREATE TABLE api_keys (
        key_id     TEXT PRIMARY KEY,
        key_hash   TEXT NOT NULL,
        org_id     TEXT NOT NULL,
        user_id    TEXT,               -- NULL: the key covers the whole organization
        scopes     TEXT NOT NULL,      -- JSON list of §23.6 scopes
        label      TEXT,
        created_at TEXT NOT NULL,
        revoked_at TEXT
    );
    CREATE INDEX api_keys_org ON api_keys (org_id);
    """,
    # v5: sandbox keys (developer testing). Sandbox events and orders are flagged so live totals and
    # fee reports leave them out; existing rows are live.
    """
    ALTER TABLE api_keys ADD COLUMN sandbox INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE events ADD COLUMN sandbox INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE orders ADD COLUMN sandbox INTEGER NOT NULL DEFAULT 0;
    """,
    # v6: efficiency figures (efficiency.py, spec §21). Whether token counts were estimated is back-filled
    # from each event's JSON; useful_output is NULL where the client didn't report it.
    """
    ALTER TABLE events ADD COLUMN tokens_estimated INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE events ADD COLUMN useful_output INTEGER;
    UPDATE events SET tokens_estimated = COALESCE(json_extract(data, '$.tokens_estimated'), 0);
    """,
]


def default_database_path() -> Path:
    """Per-user data directory, never inside the repo (and so never on a removable drive by accident)."""
    import os
    import sys

    if sys.platform == "darwin":
        base = Path.home() / "Library" / "Application Support"
    elif sys.platform == "win32":
        base = Path(os.environ.get("LOCALAPPDATA", Path.home() / "AppData" / "Local"))
    else:
        base = Path(os.environ.get("XDG_DATA_HOME", Path.home() / ".local" / "share"))
    return base / "stardust" / "core.db"


def _utc(ts: datetime) -> str:
    return ts.astimezone(timezone.utc).isoformat()


def _json(obj: Any) -> str:
    return json.dumps(obj, default=str, separators=(",", ":"))


@dataclass(frozen=True)
class Aggregate:
    """Totals over a set of events, as the summary endpoint and indicator code need them."""

    events: int
    tokens_in: int
    tokens_out: int
    tokens_cached_in: int
    cost_usd: float  # over events with a known price
    cost_known_events: int
    energy_wh: float
    co2e_g: float
    water_ml: float
    water_onsite_ml: float  # over events with the split (methodology 0.2+)
    water_offsite_ml: float
    heat_rejected_wh: float
    heat_recovered_wh: Optional[float]  # None when no event reported an Energy Reuse Factor
    heat_recovered_events: int


class Store:
    """Thread-safe SQLite store. ``path=":memory:"`` gives a private in-memory database (tests)."""

    def __init__(self, path: Union[str, Path] = ":memory:"):
        self.path = str(path)
        if self.path != ":memory:":
            Path(self.path).parent.mkdir(parents=True, exist_ok=True)
        # One connection, serialized by a lock: SQLite has a single writer anyway, and Core's
        # queries are short. check_same_thread=False because FastAPI's thread pool and the
        # gRPC receiver's event loop both call in.
        self._conn = sqlite3.connect(self.path, check_same_thread=False, isolation_level=None)
        self._conn.row_factory = sqlite3.Row
        self._lock = threading.RLock()
        with self._lock:
            if self.path != ":memory:":
                self._conn.execute("PRAGMA journal_mode=WAL")
            # NORMAL is durable in WAL mode except for the last transactions on power loss.
            self._conn.execute("PRAGMA synchronous=NORMAL")
            self._conn.execute("PRAGMA busy_timeout=5000")
            self._conn.execute("PRAGMA foreign_keys=ON")
            self._migrate()

    # --- lifecycle ----------------------------------------------------------------------

    def _migrate(self) -> None:
        version = self._conn.execute("PRAGMA user_version").fetchone()[0]
        if version > SCHEMA_VERSION:
            raise RuntimeError(f"{self.path} has schema v{version}; this Core understands up to v{SCHEMA_VERSION}")
        for target in range(version + 1, SCHEMA_VERSION + 1):
            with self._transaction():
                for statement in _MIGRATIONS[target - 1].split(";"):
                    if statement.strip():
                        self._conn.execute(statement)
                self._conn.execute(f"PRAGMA user_version={target}")
            log.info("Database %s migrated to schema v%d", self.path, target)

    class _Tx:
        def __init__(self, conn: sqlite3.Connection):
            self.conn = conn

        def __enter__(self) -> sqlite3.Connection:
            self.conn.execute("BEGIN IMMEDIATE")
            return self.conn

        def __exit__(self, exc_type: Any, *_: Any) -> None:
            self.conn.execute("ROLLBACK" if exc_type else "COMMIT")

    def _transaction(self) -> "Store._Tx":
        return Store._Tx(self._conn)

    def close(self) -> None:
        with self._lock:
            self._conn.close()

    # --- events --------------------------------------------------------------------------

    def get_event(self, event_id: UUID) -> Optional[EnrichedEvent]:
        with self._lock:
            row = self._conn.execute("SELECT data FROM events WHERE event_id = ?", (str(event_id),)).fetchone()
        return EnrichedEvent.model_validate_json(row["data"]) if row else None

    def insert_event(self, e: EnrichedEvent, *, sandbox: bool = False) -> bool:
        """Store an event. Returns False (and stores nothing) if its event_id already exists."""
        with self._lock:
            cur = self._conn.execute(
                """INSERT INTO events (event_id, ts, user_id, org_id, source_layer, provider, model, region,
                       tokens_in, tokens_out, tokens_cached_in, cost_usd, energy_wh, co2e_g, water_ml,
                       water_onsite_ml, water_offsite_ml, heat_rejected_wh, heat_recovered_wh,
                       confidence_tier, indicator_code, data, sandbox, tokens_estimated, useful_output)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                   ON CONFLICT (event_id) DO NOTHING""",
                (
                    str(e.event_id), _utc(e.timestamp),
                    str(e.user_id) if e.user_id else None, str(e.org_id) if e.org_id else None,
                    e.source_layer.value, e.provider, e.model, e.region,
                    e.tokens_in, e.tokens_out, e.tokens_cached_in, e.cost_usd,
                    e.energy_wh, e.co2e_g, e.water_ml,
                    e.water_onsite_ml, e.water_offsite_ml, e.heat_rejected_wh, e.heat_recovered_wh,
                    e.confidence_tier.value, e.indicator_code,
                    e.model_dump_json(), int(sandbox), int(e.tokens_estimated),
                    None if e.useful_output is None else int(e.useful_output),
                ),
            )
            return cur.rowcount == 1

    def recent_events(self, *, user_id: Optional[UUID] = None, org_id: Optional[UUID] = None,
                      limit: int = 50, sandbox: bool = False) -> List[EnrichedEvent]:
        where, args = self._filters(user_id, org_id, None, None, sandbox)
        sql = f"SELECT data FROM events {where} ORDER BY ts DESC, rowid DESC LIMIT ?"
        args.append(limit)
        with self._lock:
            rows = self._conn.execute(sql, args).fetchall()
        return [EnrichedEvent.model_validate_json(r["data"]) for r in rows]

    def aggregate(self, *, user_id: Optional[UUID] = None, org_id: Optional[UUID] = None,
                  since: Optional[datetime] = None, until: Optional[datetime] = None,
                  sandbox: bool = False) -> Aggregate:
        """Totals over live events, or (``sandbox=True``) over sandbox events only. Never both."""
        where, args = self._filters(user_id, org_id, since, until, sandbox)
        with self._lock:
            r = self._conn.execute(
                f"""SELECT COUNT(*) AS events,
                          COALESCE(SUM(tokens_in), 0) AS tokens_in,
                          COALESCE(SUM(tokens_out), 0) AS tokens_out,
                          COALESCE(SUM(tokens_cached_in), 0) AS tokens_cached_in,
                          COALESCE(SUM(cost_usd), 0) AS cost_usd,
                          COUNT(cost_usd) AS cost_known_events,
                          COALESCE(SUM(energy_wh), 0) AS energy_wh,
                          COALESCE(SUM(co2e_g), 0) AS co2e_g,
                          COALESCE(SUM(water_ml), 0) AS water_ml,
                          COALESCE(SUM(water_onsite_ml), 0) AS water_onsite_ml,
                          COALESCE(SUM(water_offsite_ml), 0) AS water_offsite_ml,
                          COALESCE(SUM(heat_rejected_wh), 0) AS heat_rejected_wh,
                          SUM(heat_recovered_wh) AS heat_recovered_wh,
                          COUNT(heat_recovered_wh) AS heat_recovered_events
                   FROM events {where}""",
                args,
            ).fetchone()
        return Aggregate(**{k: r[k] for k in r.keys()})

    def daily(self, *, user_id: Optional[UUID] = None, org_id: Optional[UUID] = None,
              since: Optional[datetime] = None, until: Optional[datetime] = None,
              sandbox: bool = False) -> List[Dict[str, Any]]:
        """Per-day (UTC) totals for dashboards (§6.3)."""
        where, args = self._filters(user_id, org_id, since, until, sandbox)
        with self._lock:
            rows = self._conn.execute(
                f"""SELECT substr(ts, 1, 10) AS day, COUNT(*) AS events,
                          COALESCE(SUM(tokens_in), 0) AS tokens_in, COALESCE(SUM(tokens_out), 0) AS tokens_out,
                          COALESCE(SUM(cost_usd), 0) AS cost_usd, COALESCE(SUM(energy_wh), 0) AS energy_wh,
                          COALESCE(SUM(co2e_g), 0) AS co2e_g, COALESCE(SUM(water_ml), 0) AS water_ml,
                          COALESCE(SUM(water_onsite_ml), 0) AS water_onsite_ml,
                          COALESCE(SUM(water_offsite_ml), 0) AS water_offsite_ml,
                          COALESCE(SUM(heat_rejected_wh), 0) AS heat_rejected_wh,
                          SUM(heat_recovered_wh) AS heat_recovered_wh
                   FROM events {where} GROUP BY day ORDER BY day""",
                args,
            ).fetchall()
        return [dict(r) for r in rows]

    def usage_by(self, group: str, *, user_id: Optional[UUID] = None, org_id: Optional[UUID] = None,
                 since: Optional[datetime] = None, until: Optional[datetime] = None, sandbox: bool = False,
                 reported_tokens_only: bool = False) -> List[Dict[str, Any]]:
        """Usage per ``"model"`` or per ``"day"`` (UTC), for the efficiency figures (efficiency.py).

        ``priced_*`` columns cover only calls with a known price, so costs divide by the right calls.
        ``reported_tokens_only`` leaves out calls with estimated or missing token counts.
        """
        keys = {"model": "provider, model", "day": "substr(ts, 1, 10) AS day"}[group]
        by = {"model": "provider, model", "day": "day"}[group]
        where, args = self._filters(user_id, org_id, since, until, sandbox)
        if reported_tokens_only:
            where += " AND tokens_estimated = 0 AND (tokens_in IS NOT NULL OR tokens_out IS NOT NULL)"
        priced = "CASE WHEN cost_usd IS NOT NULL THEN {} END"
        outcome = "CASE WHEN useful_output IS NOT NULL THEN {} END"
        sums = {
            "tokens_in": "tokens_in", "tokens_out": "tokens_out", "tokens_cached_in": "tokens_cached_in",
            "cost_usd": "cost_usd", "energy_wh": "energy_wh", "co2e_g": "co2e_g",
            "token_energy_wh": "CASE WHEN tokens_in IS NOT NULL OR tokens_out IS NOT NULL THEN energy_wh END",
            "estimated_calls": "tokens_estimated",
            "priced_tokens_in": priced.format("tokens_in"), "priced_tokens_out": priced.format("tokens_out"),
            "priced_tokens_cached_in": priced.format("tokens_cached_in"),
            "useful_calls": "useful_output",
            "outcome_cost_usd": outcome.format("cost_usd"), "outcome_energy_wh": outcome.format("energy_wh"),
        }
        columns = ", ".join(f"COALESCE(SUM({expr}), 0) AS {name}" for name, expr in sums.items())
        with self._lock:
            rows = self._conn.execute(
                f"""SELECT {keys}, COUNT(*) AS calls, COUNT(cost_usd) AS priced_calls,
                          COUNT(useful_output) AS outcome_calls, COUNT({outcome.format("cost_usd")}) AS outcome_priced_calls,
                          COALESCE(MAX(tokens_in), 0) AS max_tokens_in, {columns}
                   FROM events {where} GROUP BY {by} ORDER BY {by}""",
                args,
            ).fetchall()
        return [dict(r) for r in rows]

    @staticmethod
    def _filters(user_id: Optional[UUID], org_id: Optional[UUID], since: Optional[datetime],
                 until: Optional[datetime], sandbox: bool = False) -> Tuple[str, List[Any]]:
        # Live and sandbox data never mix in a query.
        clauses, args = ["sandbox = ?"], [int(sandbox)]
        if user_id is not None:
            clauses.append("user_id = ?")
            args.append(str(user_id))
        if org_id is not None:
            clauses.append("org_id = ?")
            args.append(str(org_id))
        if since is not None:
            clauses.append("ts >= ?")
            args.append(_utc(since))
        if until is not None:
            clauses.append("ts < ?")
            args.append(_utc(until))
        return "WHERE " + " AND ".join(clauses), args

    def delete_user_events(self, user_id: UUID) -> int:
        """Erase a user's events (§14.1 deletion controls). Returns how many were deleted."""
        with self._lock:
            return self._conn.execute("DELETE FROM events WHERE user_id = ?", (str(user_id),)).rowcount

    def purge_events_before(self, cutoff: datetime) -> int:
        """Retention limit (§14.1): delete events older than ``cutoff``."""
        with self._lock:
            return self._conn.execute("DELETE FROM events WHERE ts < ?", (_utc(cutoff),)).rowcount

    # --- broker: providers, quotes, orders ------------------------------------------------------

    def save_provider(self, provider_id: str, status: str, data: Dict[str, Any]) -> None:
        with self._lock:
            self._conn.execute(
                """INSERT INTO providers (provider_id, status, data) VALUES (?, ?, ?)
                   ON CONFLICT (provider_id) DO UPDATE SET status = excluded.status, data = excluded.data""",
                (provider_id, status, _json(data)),
            )

    def load_providers(self) -> List[Dict[str, Any]]:
        with self._lock:
            rows = self._conn.execute("SELECT data FROM providers ORDER BY provider_id").fetchall()
        return [json.loads(r["data"]) for r in rows]

    def save_quote(self, quote_id: UUID, expires_at: datetime, data: Dict[str, Any]) -> None:
        with self._lock:
            self._conn.execute(
                "INSERT INTO quotes (quote_id, expires_at, data) VALUES (?, ?, ?)",
                (str(quote_id), _utc(expires_at), _json(data)),
            )

    def take_quote(self, quote_id: UUID) -> Optional[Dict[str, Any]]:
        """Remove and return a quote. Atomic: of two concurrent orders for one quote, only one gets it."""
        with self._lock, self._transaction() as conn:
            row = conn.execute("SELECT data FROM quotes WHERE quote_id = ?", (str(quote_id),)).fetchone()
            if row is None:
                return None
            conn.execute("DELETE FROM quotes WHERE quote_id = ?", (str(quote_id),))
        return json.loads(row["data"])

    def purge_expired_quotes(self, now: Optional[datetime] = None) -> int:
        with self._lock:
            return self._conn.execute(
                "DELETE FROM quotes WHERE expires_at < ?", (_utc(now or datetime.now(timezone.utc)),)
            ).rowcount

    def save_order(self, order_id: UUID, subscriber_id: str, status: str, created_at: datetime,
                   data: Dict[str, Any], *, provider_price_usd: Optional[float] = None,
                   fee_usd: Optional[float] = None, total_usd: Optional[float] = None,
                   sandbox: bool = False) -> None:
        with self._lock:
            self._conn.execute(
                """INSERT INTO orders (order_id, subscriber_id, status, created_at, data,
                                      provider_price_usd, fee_usd, total_usd, sandbox)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                   ON CONFLICT (order_id) DO UPDATE SET status = excluded.status, data = excluded.data""",
                (str(order_id), subscriber_id, status, _utc(created_at), _json(data),
                 provider_price_usd, fee_usd, total_usd, int(sandbox)),
            )

    def fee_totals(self, since: datetime, until: datetime) -> Dict[str, Dict[str, Any]]:
        """Order counts and money per fulfillment status, for live orders created in [since, until).
        Sandbox orders moved no money, so they are never counted."""
        with self._lock:
            rows = self._conn.execute(
                """SELECT status, COUNT(*) AS orders,
                          COALESCE(SUM(provider_price_usd), 0) AS provider_payouts_usd,
                          COALESCE(SUM(fee_usd), 0) AS fees_usd,
                          COALESCE(SUM(total_usd), 0) AS total_billed_usd
                   FROM orders WHERE created_at >= ? AND created_at < ? AND sandbox = 0 GROUP BY status""",
                (_utc(since), _utc(until)),
            ).fetchall()
        return {r["status"]: {k: r[k] for k in r.keys() if k != "status"} for r in rows}

    def load_order(self, order_id: UUID) -> Optional[Dict[str, Any]]:
        with self._lock:
            row = self._conn.execute("SELECT data FROM orders WHERE order_id = ?", (str(order_id),)).fetchone()
        return json.loads(row["data"]) if row else None

    # --- API keys (auth.py) ---------------------------------------------------------------------

    def save_api_key(self, key_id: str, key_hash: str, org_id: UUID, user_id: Optional[UUID],
                     scopes: List[str], label: Optional[str], created_at: datetime, *, sandbox: bool = False) -> None:
        with self._lock:
            self._conn.execute(
                """INSERT INTO api_keys (key_id, key_hash, org_id, user_id, scopes, label, created_at, sandbox)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?)""",
                (key_id, key_hash, str(org_id), str(user_id) if user_id else None,
                 _json(sorted(scopes)), label, _utc(created_at), int(sandbox)),
            )

    def load_api_key(self, key_id: str) -> Optional[Dict[str, Any]]:
        """The stored key, including its hash (for checking a presented key). None if unknown."""
        with self._lock:
            row = self._conn.execute("SELECT * FROM api_keys WHERE key_id = ?", (key_id,)).fetchone()
        return self._api_key(row, with_hash=True) if row else None

    def list_api_keys(self, org_id: Optional[UUID] = None) -> List[Dict[str, Any]]:
        """Keys without their hashes, newest first."""
        sql, args = "SELECT * FROM api_keys", []
        if org_id is not None:
            sql += " WHERE org_id = ?"
            args.append(str(org_id))
        with self._lock:
            rows = self._conn.execute(sql + " ORDER BY created_at DESC, rowid DESC", args).fetchall()
        return [self._api_key(r) for r in rows]

    def revoke_api_key(self, key_id: str, at: datetime) -> Optional[Dict[str, Any]]:
        """Revoke a key (idempotent: the first revocation time stays). None if unknown."""
        with self._lock:
            self._conn.execute("UPDATE api_keys SET revoked_at = ? WHERE key_id = ? AND revoked_at IS NULL",
                               (_utc(at), key_id))
            row = self._conn.execute("SELECT * FROM api_keys WHERE key_id = ?", (key_id,)).fetchone()
        return self._api_key(row) if row else None

    @staticmethod
    def _api_key(row: sqlite3.Row, with_hash: bool = False) -> Dict[str, Any]:
        d = dict(row)
        d["scopes"] = json.loads(d["scopes"])
        d["sandbox"] = bool(d.get("sandbox"))
        if not with_hash:
            d.pop("key_hash")
        return d

    # --- maintenance ------------------------------------------------------------------------------

    def stats(self) -> Dict[str, Any]:
        with self._lock:
            counts = {t: self._conn.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0]  # noqa: S608 - fixed names
                      for t in ("events", "providers", "quotes", "orders", "api_keys")}
            version = self._conn.execute("PRAGMA user_version").fetchone()[0]
        return {"path": self.path, "schema_version": version, "rows": counts}

    def retention_cutoff(self, days: int) -> datetime:
        return datetime.now(timezone.utc) - timedelta(days=days)

    def __iter__(self) -> Iterator[EnrichedEvent]:  # pragma: no cover - convenience for exports
        with self._lock:
            rows = self._conn.execute("SELECT data FROM events ORDER BY ts").fetchall()
        return (EnrichedEvent.model_validate_json(r["data"]) for r in rows)
