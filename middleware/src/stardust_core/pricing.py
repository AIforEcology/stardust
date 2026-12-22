"""Token pricing from BerriAI/litellm's model_prices_and_context_window.json (MIT), spec §9.4.

The file is data, not code: it is schema-checked on load (§14.2) and entries that
don't carry sane per-token prices are dropped rather than trusted.
"""

from __future__ import annotations

import logging
import math
import re
from dataclasses import dataclass, field
from datetime import date
from pathlib import Path
from typing import Dict, FrozenSet, List, Optional

from .config import load_json

log = logging.getLogger(__name__)

# litellm prefixes some keys with a routing provider; map Stardust provider slugs to them.
# "anthropic." (Bedrock) is last: some older Claude models are only listed there.
_PROVIDER_PREFIXES = {
    "anthropic": ["anthropic/", "anthropic."],
    "openai": ["openai/"],
    "google": ["gemini/", "vertex_ai/"],
}

# A per-token price above this is almost certainly a corrupted entry ($1,000 per 1k tokens).
_MAX_SANE_PRICE_PER_TOKEN = 1.0

# Service tier → the suffix litellm puts on its price keys, e.g. "input_cost_per_token_batches".
_TIER_SUFFIXES = {"batch": "_batches", "flex": "_flex", "priority": "_priority"}


@dataclass(frozen=True)
class Price:
    input_per_token: float
    output_per_token: float
    # Prompt-cache read price; None means the source doesn't list one (cached tokens then bill as input).
    cache_read_per_token: Optional[float] = None
    # Prompt-cache write price; None means the source doesn't list one (written tokens then bill as input).
    cache_write_per_token: Optional[float] = None
    # Prices for batch, flex and priority, where the source lists them.
    service_tiers: Dict[str, "Price"] = field(default_factory=dict, hash=False)

    def for_tier(self, service_tier: Optional[str]) -> "Price":
        """The price for a service tier; the standard price when the tier has none listed."""
        return self.service_tiers.get(service_tier or "standard", self)


# Features that would break a workload if a model lacked them.
_CAPABILITIES = ("supports_function_calling", "supports_response_schema", "supports_vision", "supports_pdf_input")


@dataclass(frozen=True)
class ModelInfo:
    """What the price file says about a model besides its price."""

    max_input_tokens: Optional[int]
    retires: Optional[date]
    capabilities: FrozenSet[str]


class PricingTable:
    def __init__(self, prices: Dict[str, Price], source: str, info: Optional[Dict[str, ModelInfo]] = None):
        self._prices = prices
        self._info = info or {}
        self.source = source
        self._dated_cache: Dict[str, Optional[str]] = {}

    def __len__(self) -> int:
        return len(self._prices)

    @classmethod
    def empty(cls) -> "PricingTable":
        return cls({}, source="none")

    @classmethod
    def load(cls, path: Path) -> "PricingTable":
        if not path.exists():
            log.warning("Pricing file %s not found; cost_usd will be null. Run scripts/update_pricing.py.", path)
            return cls.empty()
        table = cls.from_raw(load_json(path), source=str(path))
        log.info("Loaded %d priced models from %s", len(table), path)
        return table

    @classmethod
    def from_raw(cls, raw: object, source: str) -> "PricingTable":
        if not isinstance(raw, dict):
            raise ValueError(f"{source}: expected a JSON object keyed by model name")
        prices: Dict[str, Price] = {}
        info: Dict[str, ModelInfo] = {}
        for name, entry in raw.items():
            if name == "sample_spec" or not isinstance(entry, dict):
                continue
            tiers = {tier: p for tier, suffix in _TIER_SUFFIXES.items() if (p := _parse_price(entry, suffix))}
            price = _parse_price(entry, service_tiers=tiers)
            if price:
                prices[name.lower()] = price
                info[name.lower()] = _parse_info(entry)
        return cls(prices, source=source, info=info)

    def diff(self, newer: "PricingTable") -> Dict[str, List[str]]:
        """Models added, removed and re-priced going from this table to ``newer``."""
        old, new = self._prices, newer._prices
        return {
            "added": sorted(new.keys() - old.keys()),
            "removed": sorted(old.keys() - new.keys()),
            "changed": sorted(k for k in old.keys() & new.keys() if old[k] != new[k]),
        }

    def lookup(self, provider: str, model: str) -> Optional[Price]:
        key = self._key(provider, model)
        return self._prices[key] if key else None

    def info(self, provider: str, model: str) -> Optional[ModelInfo]:
        key = self._key(provider, model)
        return self._info.get(key) if key else None

    def _key(self, provider: str, model: str) -> Optional[str]:
        """The price file's name for a model."""
        model = model.lower()
        if model in self._prices:
            return model
        prefixes = ["", *_PROVIDER_PREFIXES.get(provider.lower(), [f"{provider.lower()}/"])]
        for prefix in prefixes[1:]:
            if prefix + model in self._prices:
                return prefix + model
        # Fall back to a dated snapshot, e.g. "claude-opus-4-1" → "anthropic.claude-opus-4-1-20250805-v1:0".
        for prefix in prefixes:
            hit = self._dated(prefix + model)
            if hit:
                return hit
        return None

    def _dated(self, name: str) -> Optional[str]:
        if name not in self._dated_cache:
            pattern = re.compile(re.escape(name) + r"-\d{8}(-v\d+(:\d+)?)?$")
            matches = sorted(k for k in self._prices if pattern.match(k))
            # Latest snapshot wins.
            self._dated_cache[name] = matches[-1] if matches else None
        return self._dated_cache[name]

    def cost_usd(
        self,
        provider: str,
        model: str,
        tokens_in: Optional[int],
        tokens_out: Optional[int],
        tokens_cached_in: Optional[int] = None,
        tokens_cache_write: Optional[int] = None,
        service_tier: Optional[str] = None,
    ) -> Optional[float]:
        if tokens_in is None and tokens_out is None:
            return None
        price = self.lookup(provider, model)
        if price is None:
            return None
        price = price.for_tier(service_tier)
        cached = min(tokens_cached_in or 0, tokens_in or 0)
        written = min(tokens_cache_write or 0, (tokens_in or 0) - cached)
        read_rate = price.cache_read_per_token if price.cache_read_per_token is not None else price.input_per_token
        write_rate = price.cache_write_per_token if price.cache_write_per_token is not None else price.input_per_token
        return (
            ((tokens_in or 0) - cached - written) * price.input_per_token
            + cached * read_rate
            + written * write_rate
            + (tokens_out or 0) * price.output_per_token
        )


def _parse_price(entry: dict, suffix: str = "", service_tiers: Optional[Dict[str, Price]] = None) -> Optional[Price]:
    """One set of prices from a litellm entry, or None unless both input and output prices are sane."""
    p_in, p_out = entry.get("input_cost_per_token" + suffix), entry.get("output_cost_per_token" + suffix)
    if not (_is_price(p_in) and _is_price(p_out)):
        return None
    read, write = (entry.get(k + suffix) for k in ("cache_read_input_token_cost", "cache_creation_input_token_cost"))
    return Price(float(p_in), float(p_out), float(read) if _is_price(read) else None,
                 float(write) if _is_price(write) else None, service_tiers or {})


def _parse_info(entry: dict) -> ModelInfo:
    limit = entry.get("max_input_tokens")
    try:
        retires = date.fromisoformat(entry["deprecation_date"])
    except (KeyError, TypeError, ValueError):
        retires = None
    return ModelInfo(int(limit) if isinstance(limit, (int, float)) and not isinstance(limit, bool) else None, retires,
                     frozenset(c for c in _CAPABILITIES if entry.get(c) is True))


def _is_price(v: object) -> bool:
    return (
        isinstance(v, (int, float))
        and not isinstance(v, bool)
        and math.isfinite(v)
        and 0 <= v <= _MAX_SANE_PRICE_PER_TOKEN
    )
