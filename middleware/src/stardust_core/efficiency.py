"""Efficiency figures and first recommendations (spec §21), from data Core already stores.

What this does not do, on purpose:

- **No Right-Size Score (D-RSS).** 40% of it is model fit, which needs quality evidence (MFP) that
  Core doesn't have.
- **No "switch to this model".** A cheaper model is only ever suggested as worth testing.
- **No prompts.** Everything here comes from token counts, prices and modeled energy.

Recommendations use only calls whose token counts were reported, not estimated from text length.
Off by default (STARDUST_EFFICIENCY).
"""

from __future__ import annotations

from datetime import date, timedelta
from typing import Any, Dict, List, Optional

from .methodology import Methodology
from .pricing import Price

# Too few calls say little about a workload.
MIN_CALLS = 100
# Smallest saving worth someone's time to test.
MIN_SAVING = 0.10
MAX_CANDIDATES = 2
# Don't suggest moving to a model that is about to go away.
RETIREMENT_MARGIN = timedelta(days=90)
# Providers only cache prompts above a minimum length; this is comfortably over it.
CACHE_MIN_INPUT_TOKENS = 4000
CACHE_LOW_SHARE = 0.10
COST_RISE = 0.25

_TIER_RANK = {"small": 0, "mid": 1, "frontier": 2}

NOTES = [
    "Costs use list prices. Negotiated discounts aren't included, and on a flat-rate plan your bill may not change.",
    "Energy and CO₂e are modeled from token counts and model size, not measured.",
]


def _ratio(a: Optional[float], b: Optional[float]) -> Optional[float]:
    return a / b if a is not None and b else None


def _change_pct(now: Optional[float], before: Optional[float]) -> Optional[float]:
    return round((now / before - 1) * 100, 1) if now is not None and before else None


def figures(g: Dict[str, Any]) -> Dict[str, Any]:
    """Efficiency figures for one group from ``Store.usage_by`` (a model or a day)."""
    calls, tokens = g["calls"], g["tokens_in"] + g["tokens_out"]
    priced_tokens = g["priced_tokens_in"] + g["priced_tokens_out"]
    cost = g["cost_usd"] if g["priced_calls"] else None
    body: Dict[str, Any] = {
        "calls": calls,
        "tokens_in": g["tokens_in"],
        "tokens_out": g["tokens_out"],
        "cost_usd": cost,
        "cost_unknown_calls": calls - g["priced_calls"],
        "energy_wh": g["energy_wh"],
        "co2e_g": g["co2e_g"],
        "estimated_token_calls": g["estimated_calls"],
        "per_call": {
            "cost_usd": _ratio(cost, g["priced_calls"]),
            "energy_wh": g["energy_wh"] / calls,
            "co2e_g": g["co2e_g"] / calls,
        },
        "per_1k_tokens": {
            "cost_usd": _ratio(cost, priced_tokens / 1000),
            "energy_wh": _ratio(g["token_energy_wh"], tokens / 1000),
        },
        "cached_input_pct": _pct(_ratio(g["tokens_cached_in"], g["tokens_in"])),
        "useful_outputs": None,
    }
    if g["outcome_calls"]:
        # Failed calls count towards the cost of the useful ones. Unknown prices would understate it.
        known = g["outcome_priced_calls"] == g["outcome_calls"]
        body["useful_outputs"] = {
            "reported_calls": g["outcome_calls"],
            "useful_calls": g["useful_calls"],
            "cost_usd_each": _ratio(g["outcome_cost_usd"], g["useful_calls"]) if known else None,
            "energy_wh_each": _ratio(g["outcome_energy_wh"], g["useful_calls"]),
        }
    return body


def _pct(share: Optional[float]) -> Optional[float]:
    return round(share * 100, 1) if share is not None else None


def by_model(current: List[Dict[str, Any]], previous: List[Dict[str, Any]], engine: Methodology) -> List[Dict[str, Any]]:
    """Figures per model, costliest first, with the change from the previous period.

    Energy has no change figure: a new methodology version would look like a change in usage.
    """
    before = {(g["provider"], g["model"]): figures(g) for g in previous}
    rows = []
    for g in current:
        f, old = figures(g), before.get((g["provider"], g["model"]))
        rows.append({
            "provider": g["provider"], "model": g["model"], "model_tier": engine.model_tier(g["model"]), **f,
            "change_pct": {
                "calls": _change_pct(f["calls"], old["calls"]),
                "cost_usd": _change_pct(f["cost_usd"], old["cost_usd"]),
                "cost_usd_per_call": _change_pct(f["per_call"]["cost_usd"], old["per_call"]["cost_usd"]),
            } if old else None,
        })
    return sorted(rows, key=lambda r: (-(r["cost_usd"] or 0), -r["calls"], r["provider"], r["model"]))


# --- recommendations ------------------------------------------------------------------------------


def recommend(current: List[Dict[str, Any]], previous: List[Dict[str, Any]], engine: Methodology,
              candidates: Dict[str, List[str]], today: date) -> List[Dict[str, Any]]:
    """Suggestions for the period, from groups of calls with reported token counts."""
    before = {(g["provider"], g["model"]): g for g in previous}
    out = []
    for g in sorted(current, key=lambda g: (-g["cost_usd"], g["provider"], g["model"])):
        # Priced calls only, so cost and tokens describe the same calls.
        price = engine.pricing.lookup(g["provider"], g["model"])
        if g["priced_calls"] < MIN_CALLS or price is None:
            continue
        found = (
            _cost_rise(g, before.get((g["provider"], g["model"])), price),
            _models_to_test(g, price, engine, candidates.get(g["provider"], []), today),
            _check_caching(g, price),
        )
        out += [{"provider": g["provider"], "model": g["model"], **r} for r in found if r]
    return out


def _token_cost(g: Dict[str, Any], p: Price) -> float:
    """What a group's priced tokens cost at a model's standard rates."""
    read = p.cache_read_per_token if p.cache_read_per_token is not None else p.input_per_token
    cached = g["priced_tokens_cached_in"]
    return ((g["priced_tokens_in"] - cached) * p.input_per_token + cached * read
            + g["priced_tokens_out"] * p.output_per_token)


def _models_to_test(g: Dict[str, Any], price: Price, engine: Methodology, names: List[str],
                    today: date) -> Optional[Dict[str, Any]]:
    tier = engine.model_tier(g["model"])
    now_cost = _token_cost(g, price)
    if tier not in _TIER_RANK or now_cost <= 0:
        return None
    info = engine.pricing.info(g["provider"], g["model"])
    now_wh = engine.token_energy_wh(tier, g["priced_tokens_in"], g["priced_tokens_out"])
    options = []
    for name in names:
        other, new_price = engine.model_tier(name), engine.pricing.lookup(g["provider"], name)
        new_info = engine.pricing.info(g["provider"], name)
        if new_price is None or new_info is None or other not in _TIER_RANK:
            continue
        saving = 1 - _token_cost(g, new_price) / now_cost
        wh = engine.token_energy_wh(other, g["priced_tokens_in"], g["priced_tokens_out"])
        # Must cut cost without raising modeled energy.
        if saving < MIN_SAVING or wh > now_wh:
            continue
        if new_info.max_input_tokens is None or new_info.max_input_tokens < g["max_tokens_in"]:
            continue
        if new_info.retires and new_info.retires < today + RETIREMENT_MARGIN:
            continue
        # Anything the current model supports might be in use, so the other must support it too.
        if info and not info.capabilities <= new_info.capabilities:
            continue
        options.append((-_TIER_RANK[other], -saving, name, {
            "model": name,
            "model_tier": other,
            "cost_saving_pct": round(saving * 100),
            "energy_saving_pct": round((1 - wh / now_wh) * 100) if now_wh else 0,
        }))
    if not options:
        return None
    # The smallest step down first: it's the likeliest to hold quality.
    best = [o[-1] for o in sorted(options)[:MAX_CANDIDATES]]
    names_text = " or ".join(f"{o['model']} (about {o['cost_saving_pct']}% less)" for o in best)
    return {
        "type": "models_worth_testing",
        "message": f"Worth testing: {names_text}, at the same token counts. "
                   "Core hasn't checked answer quality, so test on your own work before switching.",
        "evidence": {"calls": g["priced_calls"], "cost_usd": g["cost_usd"], "largest_input_tokens": g["max_tokens_in"]},
        "candidates": best,
    }


def _check_caching(g: Dict[str, Any], price: Price) -> Optional[Dict[str, Any]]:
    per_call = g["priced_tokens_in"] / g["priced_calls"]
    share = _ratio(g["priced_tokens_cached_in"], g["priced_tokens_in"]) or 0.0
    read = price.cache_read_per_token
    if per_call < CACHE_MIN_INPUT_TOKENS or share >= CACHE_LOW_SHARE or read is None or read >= price.input_per_token:
        return None
    return {
        "type": "check_caching",
        "message": f"Calls average {per_call:,.0f} input tokens and {share * 100:.0f}% of them came from the prompt "
                   f"cache. If part of each prompt repeats, caching it could help: cached input costs "
                   f"{read / price.input_per_token * 100:.0f}% of the normal rate, though writing to the cache can cost extra.",
        "evidence": {"calls": g["priced_calls"], "input_tokens_per_call": round(per_call),
                     "cached_input_pct": _pct(share)},
    }


def _cost_rise(g: Dict[str, Any], old: Optional[Dict[str, Any]], price: Price) -> Optional[Dict[str, Any]]:
    if old is None or old["priced_calls"] < MIN_CALLS:
        return None
    now, was = g["cost_usd"] / g["priced_calls"], old["cost_usd"] / old["priced_calls"]
    if was <= 0 or now / was - 1 < COST_RISE:
        return None

    def per_call(x: Dict[str, Any], key: str) -> float:
        return x[key] / x["priced_calls"]

    output = (per_call(g, "priced_tokens_out") - per_call(old, "priced_tokens_out")) * price.output_per_token
    without_output = [{**x, "priced_tokens_out": 0} for x in (g, old)]
    inputs = (_token_cost(without_output[0], price) / g["priced_calls"]
              - _token_cost(without_output[1], price) / old["priced_calls"])
    # Whatever tokens don't explain came from the rates charged.
    causes = {"longer_outputs": output, "more_uncached_input": inputs, "rates": (now - was) - output - inputs}
    cause = max(causes, key=lambda k: causes[k])
    text = {"longer_outputs": "longer outputs", "more_uncached_input": "more input, or less of it cached",
            "rates": "a price change or a different service tier"}[cause]
    rise = round((now / was - 1) * 100)
    return {
        "type": "cost_per_call_rose",
        "message": f"Cost per call rose {rise}% from the previous period, mostly from {text}.",
        "evidence": {"calls": g["priced_calls"], "previous_calls": old["priced_calls"], "cost_usd_per_call": now,
                     "previous_cost_usd_per_call": was, "main_cause": cause},
    }
