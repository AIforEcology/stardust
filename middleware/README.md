# Stardust Core (middleware)

The service in the middle (spec §9.1, §10.4). It receives usage events from subscriber clients, enriches them with cost and environmental impact, computes the indicator code and job ID, and brokers remediation between subscribers and providers.

## Hosted Core (production)

AIforE runs Core in production at **https://core.aifore.org** (live since 2026-10-30). Check it with:

```bash
curl -s https://core.aifore.org/healthz
```

It should show `"ok": true`, `priced_models` over 1,000, `"ingest_auth"`, `"subscriber_auth"` and `"remediation_auth"` all `"required"`, and `providers` with the number of live and sandbox providers. Admin endpoints aren't reachable from the internet. Hosting, updates and backups are in [`deploy/`](../deploy/README.md).

## Run it

```bash
python3 -m venv ~/.venvs/stardust   # see the note below about USB drives
~/.venvs/stardust/bin/pip install -e "middleware[dev]" -e "providers-service[dev]"
~/.venvs/stardust/bin/python middleware/scripts/update_pricing.py   # downloads litellm's pricing file
cd middleware && ~/.venvs/stardust/bin/uvicorn stardust_core.main:app --port 8080
```

Tests: `~/.venvs/stardust/bin/pytest middleware providers-service`

> **exFAT / USB drives:** macOS writes `._*` files on exFAT volumes, and Python virtualenvs break when one lands next to a `.pth` file. Keep the virtualenv on an APFS disk (like `~/.venvs`).

## Run at login (macOS)

```bash
middleware/scripts/install-macos-service.sh
```

This installs Core as a login service (a LaunchAgent, `org.aifore.stardust-core`) on `http://127.0.0.1:8080`:

- **Runs from its own copy:** Core, its settings files and the price list are installed into `~/Library/Application Support/stardust/`, next to the database. The service never reads the repository, so it works even if the repo is on an external drive (macOS blocks login services from removable volumes).
- **Starts at login and restarts if it crashes.** Logs go to `~/Library/Logs/stardust/core.log`.
- **Update** after changing Core by running the script again. It rebuilds the copy and restarts the service. Your data is kept.
- **Remove** with `middleware/scripts/install-macos-service.sh --uninstall`. This stops the service but keeps your data.

To set other options, such as `STARDUST_OTLP_ENDPOINT`, put them in `~/Library/Application Support/stardust/service.env`, one `KEY=VALUE` per line, and re-run the script. Don't edit the plist directly: the script rewrites it on every run.

## API

| Method | Path | Purpose |
|---|---|---|
| `POST` | `/v1/events` | Send a usage event; returns the enriched event. A repeated `event_id` returns the original and isn't counted twice |
| `POST` | `/v1/installs` | Register a Stargrain client install; returns its own key, once (`STARDUST_SELF_REGISTRATION`). Optional body `{"client": "desktop"}` (`browser-extension`, `desktop`, `cli`, `android`, `ios`) is recorded in the key's label; without it the install is a browser extension |
| `POST` | `/v1/traces` | OTLP/HTTP trace receiver (protobuf or JSON, optionally gzipped). GenAI spans become events |
| `GET` | `/v1/events?user_id=&limit=` | Recent enriched events. With a key, only the key's organization (and user) |
| `GET` | `/v1/summary?user_id=&org_id=&since=&until=` | Totals plus an aggregate indicator code, for a user, an org or everything, over an optional time window |
| `GET` | `/v1/summary/daily?user_id=&org_id=&since=&until=` | The same totals per UTC day, for trend charts |
| `GET` | `/v1/auth/principal` | The organization, user and scopes the caller's key grants. For services acting for a subscriber, such as the MCP servers. `404` when subscriber auth is off |
| `GET` | `/v1/methodology` | The exact factor set in use, for auditability |
| `GET` | `/v1/pricing/status` | Pricing source, last refresh, last error, and models added/removed/re-priced |
| `POST` | `/v1/remediation/quotes` | `request_quote(co2e_g, tier_preference)`. A sandbox key gets sandbox quotes only |
| `POST` | `/v1/remediation/orders` | `submit_remediation_order(quote_id, payment_ref)`. With a key, recorded under its organization and user |
| `GET` | `/v1/remediation/orders/{id}` | `get_fulfillment_status(order_id)`. With a key, only the key's own orders |
| `POST` | `/v1/donations` | `request_donation()`: returns AIforE's donation link; Core never handles money |
| `GET` | `/v1/fees/terms` | The tech operations fee, publicly disclosed (`/v1/broker/terms` still works) |
| `GET` | `/v1/providers` | Approved live providers (sandbox providers aren't listed) |
| `POST` | `/v1/admin/providers` | Register a provider by URL (stays pending) |
| `POST` | `/v1/admin/providers/{id}/approve` | Vet a provider and assign its tier: `{tier, sandbox?}`. `sandbox: true` makes it a test provider for sandbox keys only |
| `POST` | `/v1/admin/providers/{id}/delist` | Remove a provider from new quotes |
| `POST` | `/v1/admin/pricing/refresh` | Refresh pricing now |
| `DELETE` | `/v1/admin/users/{user_id}/events` | Erase one user's events (§14.1) |
| `POST` | `/v1/admin/keys` | Issue a subscriber API key: `{org_id, user_id?, scopes?, label?, sandbox?}`. The key is in the response once |
| `GET` | `/v1/admin/keys?org_id=` | List keys (never the key or its hash) |
| `POST` | `/v1/admin/keys/{key_id}/revoke` | Revoke a key |
| `GET` | `/v1/admin/fees?since=&until=` | Tech operations fees, provider payouts and operating-cost coverage (default: this month; `/v1/admin/broker/fees` still works) |

Admin endpoints need `STARDUST_ADMIN_TOKEN` set on the server and sent as `X-Stardust-Admin-Token`. They are off when the variable is unset.

## Subscriber API keys

The read endpoints (`/v1/summary`, `/v1/summary/daily` and `GET /v1/events`) can be limited to the caller's own organization (spec §23.6). This is **off by default**. Set `STARDUST_SUBSCRIBER_AUTH`:

| Mode | Without a key | With a key |
|---|---|---|
| `off` (default) | Served as before | The header is ignored |
| `optional` | Served as before | Held to the key: its organization, and its user if set |
| `required` | `401` | Held to the key |

Use `optional` while moving existing clients to keys, then `required`.

1. **Issue a key** for an organization, and optionally one user in it:

   ```bash
   curl -s -X POST -H "X-Stardust-Admin-Token: $STARDUST_ADMIN_TOKEN" -H "Content-Type: application/json" \
     -d '{"org_id": "<org uuid>", "label": "reporting"}' http://127.0.0.1:8080/v1/admin/keys
   ```

   The response contains `key` (`sdk_<key_id>_<secret>`). It is shown only this once; Core stores only its SHA-256 hash.
2. **Call with it:** `Authorization: Bearer sdk_…`.

With a key:
- Queries are pinned to the key's organization, and to its user for a user-level key.
- Asking for another organization or user returns `403` with `"reason": "forbidden_scope"`, never someone else's data.
- A missing, unknown or revoked key returns `401` with `"reason": "unauthorized"`.

Keys carry the spec's OAuth scopes: `reporting.read` (the default and the one these endpoints need), `ingest.write` (sending usage), `remediation.write` (quotes and orders), `provider.read`, `operator.lifecycle.read` and `operator.lifecycle.write`.

**Ingestion** is covered by `STARDUST_INGEST_AUTH` and **remediation** by `STARDUST_REMEDIATION_AUTH`, with the same three modes. `/healthz` shows each mode.

### Remediation with keys

With `STARDUST_REMEDIATION_AUTH` set to `optional` (a key, if sent) or `required`:

- Quotes and orders need `remediation.write`. Order status accepts `reporting.read` or `remediation.write`.
- An order is recorded under the key's organization, and its user for a user-level key. `subscriber_id` becomes optional and defaults to that user or organization.
- A key only sees its own orders. Another organization's order, another user's (for a user-level key) or one from the other side of the sandbox returns `404`, as if it didn't exist. Only the organization that asked for a quote can order it.

### Sandbox keys

A **sandbox key** lets a developer test an integration end to end without touching real data or real money. Issue one with `"sandbox": true`. Sandbox and live never mix:

| | Sandbox key | Live key (or no key) |
|---|---|---|
| Quotes | Only from providers approved with `"sandbox": true` | Only from live providers |
| Quotes, orders, certificates | Carry `"sandbox": true`. Order status adds "Sandbox test order: no carbon was removed and no money moved." | `"sandbox": false` |
| Usage events | Stored flagged; not exported over OTLP | Stored and exported as usual |
| `/v1/summary`, `/daily`, `GET /v1/events` | The key's sandbox events only, with `"sandbox": true` | Live events only |
| `/v1/admin/fees` | Never counted | Counted |

The hosted sandbox provider is the mock provider, deployed as `sandbox-provider` ([`deploy/README.md`](../deploy/README.md#developer-sandbox)).

## Configuration

| Variable | Default |
|---|---|
| `STARDUST_METHODOLOGY_FILE` | `schema/factors/methodology-v0.3.json` |
| `STARDUST_PRICING_FILE` | `middleware/data/model_prices_and_context_window.json` (vendored, pinned copy) |
| `STARDUST_PRICING_REFRESH` | `once`: refresh at startup. Or a number of hours (e.g. `24`) to repeat, or `off` |
| `STARDUST_PRICING_REF` | `main` (litellm git ref to fetch; a commit SHA pins it) |
| `STARDUST_PRICING_URL` | litellm's raw GitHub URL, with `{ref}` substituted |
| `STARDUST_PRICING_CACHE` | `middleware/data/cache/model_prices_and_context_window.json` (gitignored) |
| `STARDUST_DONATION_URL` | AIforE's PayPal donation page |
| `STARDUST_ADMIN_TOKEN` | unset (admin disabled) |
| `STARDUST_OTLP_ENDPOINT` | unset (export off). The collector's base URL: `http://collector:4318` for HTTP, `http://collector:4317` for gRPC. A full `.../v1/traces` URL still works |
| `STARDUST_OTLP_PROTOCOL` | `http/protobuf`, or `grpc` |
| `STARDUST_OTLP_SIGNALS` | `traces,metrics` (either or both) |
| `STARDUST_OTLP_METRICS_INTERVAL` | `60` (seconds between metric exports) |
| `STARDUST_OTLP_HEADERS` | none. `key=value,key2=value2`, e.g. a vendor API key |
| `STARDUST_TECH_OPS_FEE_PCT` | `8`. AIforE's tech operations fee on remediation orders, in percent (0–100). The old name `STARDUST_BROKER_FEE_PCT` still works |
| `STARDUST_TECH_OPS_MIN_FEE_USD` | `0` (none). Minimum fee per order. The old name `STARDUST_BROKER_MIN_FEE_USD` still works |
| `STARDUST_OPERATING_COST_MONTHLY_USD` | unset. Monthly operating budget; the fee report then shows how much of it fees covered |
| `STARDUST_DATABASE_PATH` | `~/Library/Application Support/stardust/core.db` on macOS (the user data directory elsewhere). Keep it on a local disk, not a network share or USB drive |
| `STARDUST_RETENTION_DAYS` | unset (keep forever). Delete events older than this, at startup and every 6 hours |
| `STARDUST_SUBSCRIBER_AUTH` | `off`. `optional` or `required` limits the read endpoints to the caller's key ([above](#subscriber-api-keys)) |
| `STARDUST_REMEDIATION_AUTH` | `off`. `optional` or `required` puts keys on remediation (quotes, orders, order status), with the `remediation.write` scope; orders then belong to the key's organization ([above](#remediation-with-keys)) |
| `STARDUST_INGEST_AUTH` | `off`. `optional` or `required` puts keys on ingestion (`POST /v1/events`, `/v1/traces`); events are recorded under the key's organization and user. Keys need the `ingest.write` scope. The gRPC receiver refuses spans when this is `required` |
| `STARDUST_SELF_REGISTRATION` | `off`. `on` enables `POST /v1/installs`: a browser extension or native app install gets its own user-level key (`reporting.read`, `ingest.write`) in the public organization |
| `STARDUST_PUBLIC_ORG_ID` | A fixed UUID derived from aifore.org. The organization self-registered installs belong to |
| `STARDUST_REGISTRATIONS_PER_IP_PER_HOUR` | `20`. Limits scripted sign-ups |
| `STARDUST_OTLP_GRPC_LISTEN` | unset (off). Address for the OTLP/gRPC receiver, e.g. `0.0.0.0:4317`. The HTTP receiver at `/v1/traces` is always on |
| `STARDUST_EFFICIENCY` | `off`. `on` enables `GET /v1/efficiency` and `GET /v1/recommendations` ([below](#efficiency-and-recommendations)) |
| `STARDUST_FOOTPRINT_FILE` | unset (off). A DCI provider footprint file ([below](#provider-footprints-dci)). Not for production until its gates in [`docs/TODO.md`](../docs/TODO.md) are cleared |

## Provider footprints (DCI)

Off by default. Without a footprint, Core scores an event with no region on its provider's default grid, which for Anthropic, OpenAI and Google is the flat US grid (367 g CO₂/kWh, methodology 0.3.0). Data Center Intelligence ([`intel/`](../intel/README.md)) builds a footprint per provider from the facilities in the Data Center Resource Ledger, and `STARDUST_FOOTPRINT_FILE` loads it:

- **Added, never replaced.** Each provider gets its own grid, `fp:<provider>`, with a blended intensity and mix, and its default grid points at it. Core's own grids are unchanged.
- **A region still wins.** An event that names a cloud region uses that region's grid. The footprint changes only events with no region, which is every browser-extension event today.
- **Estimates are labelled.** An event scored on a footprint grid has `confidence_tier: estimated`. Every event, `/healthz` and the OTel spans carry the methodology version with a suffix (`0.3.0+dci-0.1.0`), and `/healthz` gains a `footprint` block. `/v1/methodology` shows the merged grids and the footprint's working and caveats.
- **Refused if wrong.** Core won't start with a footprint that points a provider at a grid it doesn't define, renames or replaces one of its grids, uses an unknown energy source code, has a mix that doesn't add up to 100%, or was built against another methodology version.

With the variable unset, Core answers exactly as before: no footprint code runs, and `tests/test_footprint_off.py` checks responses field by field (order, types and exact values) against ones captured before the overlay existed. Publication is gated on board sign-off of the allocation method and counsel review of right of reply ([`docs/TODO.md`](../docs/TODO.md)), so `deploy/` doesn't set it.

## Efficiency and recommendations

Off by default; set `STARDUST_EFFICIENCY=on`. Both endpoints take `days` (default 30), `user_id` and `org_id`, and follow the same key rules as `/v1/summary`.

**`GET /v1/efficiency`** gives cost, energy and CO₂e per call and per 1,000 tokens, plus the share of input served from cache, by model and by day (UTC). Each model also shows how its calls and cost changed from the previous period of the same length.

**`GET /v1/recommendations`** returns only what Core has evidence for:

| Type | When | What it says |
|---|---|---|
| `models_worth_testing` | A model from the same provider would cost at least 10% less for the same tokens, without more modeled energy | Up to two models to test, smallest step down first |
| `check_caching` | Calls average 4,000+ input tokens and under 10% is cached | Check whether part of the prompt repeats |
| `cost_per_call_rose` | Cost per call is up 25% or more from the previous period | The main cause: longer outputs, more uncached input, or rates |

- **It never says "switch".** Core has no evidence of answer quality, so it suggests testing. For the same reason there is no Right-Size Score (spec §21.3) yet.
- **Enough data only.** A model needs 100 priced calls in the period, with token counts reported by the provider. Counts estimated from text length, as in the browser extension, are left out.
- **Candidates are a reviewed list**, [`schema/model-candidates.json`](../schema/model-candidates.json). Core skips a candidate that can't take the largest input seen, lacks a feature the current model supports, is retired within 90 days, or has no known price.
- **Cost per useful output:** send `useful_output` (`true` or `false`) on an event to say whether the call produced something used. `/v1/efficiency` then shows cost and energy per useful output, with failed calls included in the cost.

## Tech operations fee

AIforE provides technology and connects buyers with credit providers. It doesn't broker credits in a financial sense: it never buys, sells or holds them, and it doesn't set their prices (see the [operating model](../docs/architecture/impact-credits.md#operating-model-technology-and-connection-not-financial-brokerage)). The **tech operations fee** pays for that technology and its operation: software, hosting, provider vetting and verification. It's a separate line from the provider's price, which the provider sets and receives in full. Donations to AIforE are separate and carry no fee (§18).

- **Rate:** `STARDUST_TECH_OPS_FEE_PCT`, default **8%** of the provider's price. It's a starting point; set it from actual operating costs. An optional minimum fee per order exists (`STARDUST_TECH_OPS_MIN_FEE_USD`) but is off by default, because pooled retail orders can be fractions of a cent.
- **Disclosure:** every quote shows `price_usd` (the provider's price), `fee_pct`, `fee_usd` and `total_usd`. `GET /v1/fees/terms` states the policy publicly.
- **Rate at quote time applies:** the fee on a quote is the one charged, and each order stores the price, fee and total it was placed at. Changing the rate never rewrites past orders.
- **Showing fees cover costs:** `GET /v1/admin/fees` reports order count, provider payouts, fees and total billed for any period (default: the current month; failed orders excluded). With `STARDUST_OPERATING_COST_MONTHLY_USD` set, it also reports the prorated budget and `coverage_pct`, the share of operating costs the fees covered.

A $20 removal order at 8%: the provider receives $20.00, AIforE's tech operations fee is $1.60, the subscriber pays $21.60 in total.

On the macOS login service, set these in `service.env` and re-run the install script.

## Storage

Core keeps events, providers, quotes and orders in one SQLite file, with no database server to install. Retries are de-duplicated by `event_id`, even across restarts, and a hard crash loses nothing committed. [`docs/architecture/database.md`](../docs/architecture/database.md) covers the design, schema, backups, performance (about 14,000 events per second, 1.6 KB per event) and the path to PostgreSQL.

## OpenTelemetry

Core works with an existing OTel pipeline both ways (spec §11). The full attribute mapping is in [`schema/otel-attributes.md`](../schema/otel-attributes.md).

- **Receive:** spans carrying `gen_ai.usage.*` become Stardust events, with no Stardust SDK needed. They can come from OpenLLMetry, OpenLIT, the official GenAI instrumentations, or the Stardust SDKs' own OTel mode.
  - **HTTP:** `http://<core>/v1/traces`, always on.
  - **gRPC:** set `STARDUST_OTLP_GRPC_LISTEN=0.0.0.0:4317`.

  A collector config:

  ```yaml
  exporters:
    otlphttp/stardust:
      traces_endpoint: http://stardust-core:8080/v1/traces
    # or, with the gRPC receiver on:
    otlp/stardust:
      endpoint: stardust-core:4317
      tls: { insecure: true }
  ```

- **Export traces:** with `STARDUST_OTLP_ENDPOINT` set, every enriched event is sent as a `stardust.impact` span with cost, energy, CO₂e, water, grade code and energy source. When the event carries trace context (it came in over OTLP, or from an SDK with OTel on), that span is a child of the original GenAI span. Your tracing backend then shows the footprint inside the request's own trace.
- **Export metrics for dashboards:** running totals are sent every `STARDUST_OTLP_METRICS_INTERVAL` seconds:
  - `stardust.ai.requests`, `stardust.ai.tokens` (split by `gen_ai.token.type`), `stardust.ai.tokens.cached`
  - `stardust.cost` (USD), `stardust.energy` (Wh), `stardust.co2e` (g), `stardust.water` (mL)

  They're broken down by provider, model, model tier, region, source layer, confidence tier, energy source, grade and (when set) `stardust.org_id`. User and event ids are deliberately left out to keep cardinality low. Any OTLP metrics backend can chart them: Prometheus through its OTLP receiver or a collector, Grafana Cloud, Datadog, and others.
- **Protocol:** set `STARDUST_OTLP_PROTOCOL=grpc` to export over gRPC; the default is HTTP.

Core never re-ingests its own spans, so pointing both directions at the same collector is safe.

## Pricing refresh

Core keeps model prices current in the background:

1. **Start:** it loads the refreshed cache if one exists and looks valid, otherwise the committed copy.
2. **Refresh:** depending on `STARDUST_PRICING_REFRESH`, it fetches litellm's current file once at startup (the default), every N hours, or never.
3. **Check:** it rejects a file with fewer than 100 valid prices, or one that would drop more than 25% of the models priced today.
4. **Swap:** it compares the new prices with the current ones, logs what was added, removed or re-priced, and switches over without a restart. The new file is saved to the cache, never over the committed copy.
5. **Failure:** a failed or rejected fetch keeps the current prices, and the error shows at `/v1/pricing/status`.

Calls that report a `service_tier` (batch, flex or priority) or `tokens_cache_write` are priced at those rates. A model without a listed rate falls back to its standard price, or to its input price for cache writes. Two things aren't modeled yet: longer cache lifetimes (e.g. 1 hour), which cost more to write, and higher rates some models charge on very long inputs.

To update the committed copy itself, run `scripts/update_pricing.py --ref <SHA>`. It applies the same checks.

## Not built yet

- Live grid-intensity feed (§8.6) and Measured-tier sources (§8.1)
- Right-sizing scores (§21.3; [first recommendations](#efficiency-and-recommendations) are built) and provider-telemetry ingestion (§20)
- Self-serve key sign-up for developers (keys are issued by AIforE for now)
