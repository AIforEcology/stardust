"""Efficiency figures and first recommendations (efficiency.py, spec §21)."""

import json
import sqlite3
from datetime import datetime, timedelta, timezone
from uuid import uuid4

import pytest
from fastapi.testclient import TestClient

from stardust_core.api import create_app
from stardust_core.config import DEFAULT_CANDIDATES, DEFAULT_ESC, DEFAULT_METHODOLOGY, Settings
from stardust_core.store import _MIGRATIONS, SCHEMA_VERSION, Store

ORG_A, ORG_B = "00000000-0000-4000-8000-00000000000a", "00000000-0000-4000-8000-00000000000b"


def price(p_in, p_out, **kw):
    return {"input_cost_per_token": p_in * 1e-6, "output_cost_per_token": p_out * 1e-6, "max_input_tokens": 1_000_000, **kw}


PRICES = {
    "claude-big-opus": price(5, 25, cache_read_input_token_cost=5e-7, supports_vision=True),
    "claude-new-opus": price(4, 20, supports_vision=True),
    "claude-new-sonnet": price(2, 10, supports_vision=True),
    "claude-new-haiku": price(0.1, 0.5, supports_vision=True),
    "claude-blind-haiku": price(0.05, 0.1),
    "claude-short-haiku": price(0.05, 0.1, supports_vision=True, max_input_tokens=1000),
    "claude-old-haiku": price(0.05, 0.1, supports_vision=True, deprecation_date="2020-01-01"),
    "mystery": price(9, 9),
}
CANDIDATES = {"providers": {"anthropic": ["claude-new-opus", "claude-new-sonnet", "claude-new-haiku", "claude-blind-haiku",
                                          "claude-short-haiku", "claude-old-haiku", "claude-not-priced", "mystery"]}}


@pytest.fixture
def make_client(tmp_path):
    prices, candidates = tmp_path / "prices.json", tmp_path / "candidates.json"
    prices.write_text(json.dumps(PRICES))
    candidates.write_text(json.dumps(CANDIDATES))
    clients = []

    def make(**kw):
        settings = Settings(DEFAULT_METHODOLOGY, DEFAULT_ESC, prices, "https://example.org/donate", "s3cret",
                            **{"efficiency": True, "candidates_path": candidates, **kw})
        c = TestClient(create_app(settings))
        c.__enter__()
        clients.append(c)
        return c

    yield make
    for c in clients:
        c.__exit__(None, None, None)


def send(c, n=1, days_ago=1.0, headers=None, **kw):
    ts = (datetime.now(timezone.utc) - timedelta(days=days_ago)).isoformat()
    body = {"source_layer": "infra_agent", "provider": "anthropic", "model": "claude-big-opus", "timestamp": ts,
            "tokens_in": 2000, "tokens_out": 300, **kw}
    for _ in range(n):
        r = c.post("/v1/events", json={**body, "event_id": str(uuid4())}, headers=headers or {})
        assert r.status_code == 200, r.text


def recs(c, **params):
    return {r["type"]: r for r in c.get("/v1/recommendations", params=params).json()["recommendations"]}


# --- the switch ---------------------------------------------------------------------------------


def test_off_by_default(make_client, monkeypatch):
    monkeypatch.delenv("STARDUST_EFFICIENCY", raising=False)
    assert Settings.from_env().efficiency is False
    c = make_client(efficiency=False)
    for path in ("/v1/efficiency", "/v1/recommendations"):
        r = c.get(path)
        assert r.status_code == 404 and r.json()["reason"] == "not_found"
    assert "efficiency" not in c.get("/healthz").json()
    assert make_client().get("/healthz").json()["efficiency"] is True


# --- figures --------------------------------------------------------------------------------------


def test_figures_per_model(make_client):
    c = make_client()
    send(c, 2, tokens_cached_in=1000)
    send(c, 1, model="claude-new-haiku")
    body = c.get("/v1/efficiency").json()
    assert [m["model"] for m in body["models"]] == ["claude-big-opus", "claude-new-haiku"]  # costliest first
    m = body["models"][0]
    each = 1000 * 5e-6 + 1000 * 5e-7 + 300 * 25e-6
    assert (m["calls"], m["model_tier"], m["cached_input_pct"]) == (2, "frontier", 50.0)
    assert m["per_call"]["cost_usd"] == pytest.approx(each)
    assert m["per_1k_tokens"]["cost_usd"] == pytest.approx(each / 2.3)
    wh = 2000 * 0.00025 + 300 * 0.0006
    assert m["per_call"]["energy_wh"] == pytest.approx(wh)
    assert m["per_1k_tokens"]["energy_wh"] == pytest.approx(wh / 2.3)
    assert m["change_pct"] is None and m["useful_outputs"] is None
    assert len(body["days"]) == 1 and body["days"][0]["calls"] == 3
    assert "sandbox" not in body


def test_unknown_prices_are_not_counted_as_free(make_client):
    c = make_client()
    send(c, model="claude-not-priced-opus")
    m = c.get("/v1/efficiency").json()["models"][0]
    assert (m["cost_usd"], m["per_call"]["cost_usd"], m["cost_unknown_calls"]) == (None, None, 1)


def test_change_from_the_previous_period(make_client):
    c = make_client()
    send(c, 2, days_ago=40)
    send(c, 3, tokens_out=700)
    m = c.get("/v1/efficiency").json()["models"][0]
    assert m["change_pct"]["calls"] == 50.0
    assert m["change_pct"]["cost_usd_per_call"] == pytest.approx((0.0275 / 0.0175 - 1) * 100, abs=0.05)


def test_cost_per_useful_output_includes_failed_calls(make_client):
    c = make_client()
    send(c, 3, useful_output=True)
    send(c, 1, useful_output=False)
    send(c, 5)  # not reported: left out, not counted as failures
    u = c.get("/v1/efficiency").json()["models"][0]["useful_outputs"]
    assert (u["reported_calls"], u["useful_calls"]) == (4, 3)
    assert u["cost_usd_each"] == pytest.approx(0.0175 * 4 / 3)


# --- recommendations -------------------------------------------------------------------------------


def test_models_worth_testing(make_client):
    c = make_client()
    send(c, 100)
    r = recs(c)["models_worth_testing"]
    # Smallest step down first; the short, retired, blind, unpriced and untiered candidates are left out.
    assert [x["model"] for x in r["candidates"]] == ["claude-new-opus", "claude-new-sonnet"]
    assert [x["cost_saving_pct"] for x in r["candidates"]] == [20, 60]
    assert [x["energy_saving_pct"] for x in r["candidates"]] == [0, 50]
    assert "hasn't checked answer quality" in r["message"]


def test_a_small_cheap_model_gets_no_cheaper_suggestion(make_client):
    c = make_client()
    send(c, 100, model="claude-new-haiku")
    assert recs(c) == {}


def test_too_few_calls_or_estimated_tokens_give_nothing(make_client):
    c = make_client()
    send(c, 99)
    send(c, 100, tokens_estimated=True)
    assert recs(c) == {}
    send(c, 1)
    assert "models_worth_testing" in recs(c)


def test_check_caching(make_client):
    c = make_client()
    send(c, 100, tokens_in=8000)
    r = recs(c)["check_caching"]
    assert r["evidence"]["input_tokens_per_call"] == 8000
    assert "costs 10% of the normal rate" in r["message"]


def test_no_caching_advice_when_input_is_short_or_already_cached(make_client):
    c = make_client()
    send(c, 100)
    assert "check_caching" not in recs(c)
    other = make_client()
    send(other, 100, tokens_in=8000, tokens_cached_in=6000)
    assert "check_caching" not in recs(other)


@pytest.mark.parametrize("before,after,cause", [
    ({}, {"tokens_out": 900}, "longer_outputs"),
    ({}, {"tokens_in": 6000}, "more_uncached_input"),
    ({"tokens_in": 9000, "tokens_cached_in": 8000}, {"tokens_in": 9000}, "more_uncached_input"),
])
def test_rising_cost_names_its_main_cause(make_client, before, after, cause):
    c = make_client()
    send(c, 100, days_ago=40, **before)
    send(c, 100, **after)
    assert recs(c)["cost_per_call_rose"]["evidence"]["main_cause"] == cause


def test_steady_cost_is_not_reported(make_client):
    c = make_client()
    send(c, 100, days_ago=40)
    send(c, 100)
    assert "cost_per_call_rose" not in recs(c)


# --- access --------------------------------------------------------------------------------------------


def test_a_key_sees_only_its_own_organization_and_sandbox(make_client):
    c = make_client(subscriber_auth="required", ingest_auth="required")

    def headers(org, **kw):
        r = c.post("/v1/admin/keys", headers={"X-Stardust-Admin-Token": "s3cret"},
                   json={"org_id": org, "scopes": ["reporting.read", "ingest.write"], **kw})
        assert r.status_code == 200, r.text
        return {"Authorization": f"Bearer {r.json()['key']}"}

    a, b, box = headers(ORG_A), headers(ORG_B), headers(ORG_A, sandbox=True)
    send(c, 100, headers=a)
    send(c, 2, headers=box)
    for path in ("/v1/efficiency", "/v1/recommendations"):
        assert c.get(path).status_code == 401
        assert c.get(path, headers=b, params={"org_id": ORG_A}).status_code == 403
    assert c.get("/v1/efficiency", headers=a).json()["models"][0]["calls"] == 100
    assert c.get("/v1/efficiency", headers=b).json()["models"] == []
    assert c.get("/v1/recommendations", headers=b).json()["recommendations"] == []
    sandbox = c.get("/v1/efficiency", headers=box).json()
    assert sandbox["sandbox"] is True and sandbox["models"][0]["calls"] == 2


# --- data ------------------------------------------------------------------------------------------------


def test_v5_database_migrates_and_backfills_estimated_tokens(tmp_path):
    db = tmp_path / "core.db"
    conn = sqlite3.connect(db)
    for script in _MIGRATIONS[:5]:
        for statement in script.split(";"):
            if statement.strip():
                conn.execute(statement)
    conn.execute("PRAGMA user_version=5")
    for i, data in enumerate(('{"tokens_estimated":true}', '{"tokens_estimated":false}', "{}")):
        conn.execute("""INSERT INTO events (event_id, ts, source_layer, provider, model, tokens_in, energy_wh, co2e_g,
                            water_ml, confidence_tier, indicator_code, data)
                        VALUES (?, '2026-12-01T00:00:00+00:00', 'infra_agent', 'x', 'm', 10, 1, 1, 1, 'modeled', 'C', ?)""",
                     (str(i), data))
    conn.commit()
    conn.close()
    store = Store(db)
    assert store.stats()["schema_version"] == SCHEMA_VERSION
    g = store.usage_by("model")[0]
    assert (g["calls"], g["estimated_calls"], g["outcome_calls"]) == (3, 1, 0)
    assert store.usage_by("model", reported_tokens_only=True)[0]["calls"] == 2


def test_candidate_file_only_names_models_core_can_size(engine):
    providers = json.loads(DEFAULT_CANDIDATES.read_text())["providers"]
    for names in providers.values():
        assert len(names) == len(set(names))
        assert "unknown" not in {engine.model_tier(n) for n in names}
