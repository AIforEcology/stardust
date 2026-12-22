from pathlib import Path

import pytest

from stardust_core.pricing import PricingTable


def test_lookup_direct_and_prefixed(pricing_file):
    t = PricingTable.load(pricing_file)
    assert t.lookup("anthropic", "claude-test-opus").output_per_token == 5e-05
    assert t.lookup("anthropic", "CLAUDE-TEST-HAIKU").input_per_token == 1e-06  # via anthropic/ prefix
    assert t.lookup("anthropic", "claude-test-legacy").input_per_token == 2e-05  # via dated Bedrock key
    assert t.lookup("openai", "claude-test-haiku") is None


def test_invalid_entries_are_dropped(pricing_file):
    t = PricingTable.load(pricing_file)
    assert t.lookup("x", "broken-model") is None
    assert t.lookup("x", "absurd-model") is None
    assert t.lookup("x", "sample_spec") is None
    assert len(t) == 3


def test_cost(pricing_file):
    t = PricingTable.load(pricing_file)
    assert t.cost_usd("anthropic", "claude-test-opus", 1000, 100) == pytest.approx(0.015)
    assert t.cost_usd("anthropic", "claude-test-opus", None, None) is None
    assert t.cost_usd("anthropic", "not-priced", 10, 10) is None


def test_cached_input_uses_cache_rate(pricing_file):
    t = PricingTable.load(pricing_file)
    # 1000 input of which 800 cached: 200 × 1e-05 + 800 × 1e-06 + 100 × 5e-05
    assert t.cost_usd("anthropic", "claude-test-opus", 1000, 100, 800) == pytest.approx(0.0078)
    # No cache price listed: cached tokens bill as input
    assert t.cost_usd("anthropic", "claude-test-haiku", 1000, 0, 800) == t.cost_usd("anthropic", "claude-test-haiku", 1000, 0)


def test_missing_file_is_empty(tmp_path: Path):
    assert len(PricingTable.load(tmp_path / "nope.json")) == 0


def test_non_object_file_rejected(tmp_path: Path):
    p = tmp_path / "list.json"
    p.write_text("[1, 2]")
    with pytest.raises(ValueError):
        PricingTable.load(p)


FULL = {"m": {
    "input_cost_per_token": 4e-6, "output_cost_per_token": 2e-5,
    "cache_read_input_token_cost": 2e-7, "cache_creation_input_token_cost": 5e-6,
    "input_cost_per_token_batches": 2e-6, "output_cost_per_token_batches": 1e-5,
    "cache_read_input_token_cost_batches": 1e-7, "cache_creation_input_token_cost_batches": 2.5e-6,
    "input_cost_per_token_priority": 8e-6, "output_cost_per_token_priority": 4e-5,
    # Incomplete tier: ignored, so flex falls back to standard.
    "input_cost_per_token_flex": 2e-6,
}}


def test_cache_write_rate():
    t = PricingTable.from_raw(FULL, "test")
    # 1000 in = 500 cached + 300 written + 200 plain
    expected = 200 * 4e-6 + 500 * 2e-7 + 300 * 5e-6 + 100 * 2e-5
    assert t.cost_usd("x", "m", 1000, 100, 500, 300) == pytest.approx(expected)
    assert t.cost_usd("x", "m", 1000, 100, 500, 300, "batch") == pytest.approx(expected / 2)


def test_cache_write_without_a_listed_rate_bills_as_input(pricing_file):
    t = PricingTable.load(pricing_file)
    assert t.cost_usd("anthropic", "claude-test-opus", 1000, 0, None, 400) == t.cost_usd("anthropic", "claude-test-opus", 1000, 0)


def test_service_tiers():
    t = PricingTable.from_raw(FULL, "test")
    standard = t.cost_usd("x", "m", 1000, 100)
    assert t.cost_usd("x", "m", 1000, 100, service_tier="standard") == standard
    assert t.cost_usd("x", "m", 1000, 100, service_tier="batch") == pytest.approx(standard / 2)
    assert t.cost_usd("x", "m", 1000, 100, service_tier="priority") == pytest.approx(standard * 2)
    assert t.cost_usd("x", "m", 1000, 100, service_tier="flex") == standard


def test_a_batch_price_change_counts_as_repriced():
    newer = {"m": {**FULL["m"], "input_cost_per_token_batches": 1e-6}}
    assert PricingTable.from_raw(FULL, "a").diff(PricingTable.from_raw(newer, "b"))["changed"] == ["m"]
