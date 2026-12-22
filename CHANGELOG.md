# Changelog

Notable changes to Project Stardust. The repository holds several packages, each with its own version. Entries name the package when a change is specific to one. Three kinds of version appear here, and they change independently:

- **Spec version:** the product specification the code implements, such as 1.4 (`schema/spec-version.json`).
- **Methodology version:** the factor set used for figures, such as 0.2 (`schema/factors/`).
- **Package versions:** semver, one per package.

Versions follow [Semantic Versioning](https://semver.org/). The format follows [Keep a Changelog](https://keepachangelog.com/).

## Unreleased

### Added
- **stardust-core: efficiency figures and first recommendations**, off by default (`STARDUST_EFFICIENCY=on`). `GET /v1/efficiency` shows cost, energy and CO₂e per call and per 1,000 tokens, by model and by day. `GET /v1/recommendations` suggests models worth testing, prompts to check for caching, and models whose cost per call rose, with the main cause. It never tells anyone to switch, because Core has no evidence of answer quality. Events take an optional `useful_output`, for cost per useful output. Database schema v6 (two new columns on `events`, applied at startup).
- **stardust-core: batch, flex, priority and cache-write pricing.** Usage events take two optional fields: `service_tier`, and `tokens_cache_write` for input tokens written to the prompt cache. Both are also read from OpenTelemetry spans. Core prices them with the rates in litellm's file; without the fields, prices are as before. Update Core before any client that sends them, because an older Core rejects unknown fields. The SDKs don't send them yet.
- **Methodology 0.3:** model tiers for families 0.2 got wrong or didn't know. GPT-5.6 Luna and Terra were treated as frontier, Gemini 4 Carbon and Argon as mid, and GPT-6 and Claude Mythos were unknown. Tiers follow each model's place in its provider's range and its list price, not measured energy. No other factor changed. New events for these models get different energy, CO₂e and water figures; stored events keep theirs. A footprint file built against 0.2 must be rebuilt, because Core refuses a mismatch.
- **Stargrain for iPhone and iPad** (`subscriber-client/native/apps/ios`, Phase 4, first part): SwiftUI over the same Rust core as an XCFramework (UniFFI Swift bindings). Main screen like the desktop panel, and a share extension, "Measure with Stargrain", that counts the characters of shared text (never the text) and records an Estimated event after the user confirms; app and extension share one install through an app group. Checked on the iOS 27.2 simulator against the hosted Core. Safari Web Extension and widgets still to come.
- **Stargrain for Android** (`subscriber-client/native/apps/android`, Phase 3 store build): Kotlin and Compose over the Rust core through the new `stargrain-ffi` crate (UniFFI). Main screen like the desktop panel, a share target that counts the characters of a copied reply or conversation (never the text) and records an Estimated event after the user confirms, and a Quick Settings tile with the latest badge. New `stargrain_core::share` splits shared text into the user's and the AI's characters. Checked on the Android 16 emulator against the hosted Core.

### Changed
- **Release extension workflow:** can also be started from GitHub's Actions tab (**Run workflow**). It reads the version from `package.json`, refuses one already released, and creates the release and its `extension-v<version>` tag together, so no tag has to be pushed. Pushing a tag works as before.
- **Stargrain desktop:** coding tools installed after Stargrain are connected within two minutes, without a restart; settings files are only rewritten when something changed.
- **Stargrain desktop: works out of the box.** The gateway is on from the first launch, release builds start at login, and installed coding tools (Claude Code, Codex CLI, Gemini CLI) are connected automatically by writing their telemetry settings, token included, into each tool's own settings file. The panel lists the tools with an off switch each, which removes exactly what was written; tools that already send telemetry elsewhere, and settings files that can't be parsed, are left alone. API addresses are never set automatically. New `stargrain connect` / `stargrain disconnect` CLI commands do the same. Checked on macOS with Claude Code 2.1.334: its telemetry reached the gateway and Core as a Measured event. Design: `docs/architecture/native-clients.md` §4.4.

### Fixed
- **stargrain-core:** `FileStore` is safe for several processes on one state file (desktop app + CLI, iOS app + share extension): reads pick up other processes' writes, and writes re-read and save under a lock file, so no process overwrites another's changes.
- **Browser extension 0.1.6:** after a Core reset, the first event was lost. The extension re-registered and retried, but the retry still named the old user, so Core refused it (403). Events sent with a key now name no user (Core takes it from the key); a Core without keys still gets the local ID. Also, the popup and the service worker could register at the same moment, leaving two installs in Core and an event under a user the popup's total doesn't show; registration now runs under a Web Lock shared by both, and a retry forgets the stored key only if it's still the one that failed. Checked in Chromium against a local Core reset between two events. Store screenshots regenerated for 0.1.6.

### Added
- **Spec 1.8:** the native clients. §2 adds the Stardust Native Apps layer; §7's `source_layer` adds `native_app`, for usage a native app measures from the screen; §12.1 adds rows for native desktop and mobile AI apps, any app's API traffic and AI coding tools; new §12.10 covers capture paths per platform, the local gateway, AI coding-tool telemetry (OTLP as JSON or protobuf, a transport detail that doesn't change what reaches Core), source layers and install registration. New `docs/stardust-spec-v1.8.docx` and Telemetry Specification T1.7 (§7 changed). `schema/` re-exported (still 218 field codes and 18 MCP tools), `usage-event.schema.json` accepts `native_app`, and every package now declares spec 1.8.
- **stardust-core:** accepts `source_layer` `native_app`; it is stored and exported like the other layers and changes no figures. `POST /v1/installs` takes an optional `{"client": "desktop"}` (`browser-extension`, `desktop`, `cli`, `android`, `ios`) and records it in the key's label; without it the install is a browser extension, and an unknown client still registers.
- **Native clients** (`subscriber-client/native/`, design in `docs/architecture/native-clients.md`), Phases 0 and 1:
  - `stargrain-core`, the shared Rust core: reply detection, context accounting, token estimates, events, consent, an offline outbox and the Core client, with test vectors shared with the browser extension and the JS SDK (`subscriber-client/conformance/`). Native captures are sent as `native_app`, and as `chat_plugin` to a Core older than spec 1.8.
  - `stargrain-gateway`, a loopback API proxy for Anthropic, OpenAI, Gemini and Ollama that measures token usage from responses, including streams, and an OTLP receiver (JSON or protobuf, optionally gzip) for Claude Code, Codex CLI and Gemini CLI.
  - `stargrain`, a diagnostic CLI, and the Stargrain desktop app (Tauri) for Windows and macOS (Linux provisional), built on all three in the new `desktop.yml` workflow.
  - `subscriber-client/adapters/apps.json`: one entry per AI product, shared by every client.

### Changed
- **Browser extension 0.1.5:** Stargrain now says it is part of the **Omnigauge Suite**: in the extension description, the store listing, and a new "Omnigauge Suite" link in the popup footer (aifore.org/omnigauge.html). The popup has a new **Take action** section, grayed out, collapsed and marked "Coming soon": Remediate, Recycled and Renewable, each showing the CO₂e, water or electricity it would offset, with a "Join the marketplace" link for providers as the only live link. Opening it sends nothing. The store package is renamed `stargrain-extension.zip`.

### Added
- **SDKs renamed to Stargrain before their first release.** The npm package is now `@aifore/stargrain` and the PyPI package is `aifore-stargrain`. The Python import is `stargrain`. The class is `Stargrain` and the error is `StargrainError`. The SDKs read `STARGRAIN_API_KEY` and `STARGRAIN_API_BASE`, and they still fall back to the older `STARDUST_*` names. Project Stardust stays the internal code name. The wire format is unchanged: Core endpoints, `stardust.*` span attributes and event ids are the same.
- **SDKs ready for outside developers (MVP).** Both SDKs are renamed to names AIforE controls (the old names belong to others) and work against hosted Core with an API key.
  - **aifore-stargrain 0.2.0** (PyPI, was `stardust-sdk` 0.1.0). The import name is now `stargrain`. **Needs Python 3.10+** (0.1.0 allowed 3.9, which is past end of life); Core, providers-service and intel still support 3.9. `Stargrain(api_key=...)` sends `Authorization: Bearer <key>`, falling back to `STARGRAIN_API_KEY`. `api_base` now defaults to `STARGRAIN_API_BASE`, else `https://core.aifore.org` (`None` still means OTel only). A 401 or 403 logs one warning and drops events without retrying; network errors and 5xx retry as before. The key never appears in logs, `repr` or errors. New helpers, separate from metering, that raise `StargrainError`: `summary()`, `summary_daily()`, `request_quote()`, `submit_order()`, `order_status()`, with typed results (`Summary`, `DailySummary`, `Quote`, `Order`, `Certificate`). Now ships `py.typed`.
  - **@aifore/stargrain 0.2.0** (npm, was `@stardust/sdk` 0.1.0): the same, as `new Stargrain({ apiBase, apiKey })`, `summary()`, `summaryDaily()`, `requestQuote()`, `submitOrder()` and `orderStatus()`, with TypeScript interfaces.
  - Release workflow `release-sdks.yml`: tags `sdk-py-v*` and `sdk-js-v*` build, test and publish with trusted publishing (OIDC on PyPI, `npm publish --provenance`). No publishing tokens are stored.
  - CI tests the SDK on Python 3.10 (its floor) and 3.12; the `python (3.9)` job now covers only Core, providers-service and intel. Auto-deploy's required checks add `python (3.10)` and `e2e-sandbox`, and it rebuilds the `sandbox-provider` service when `providers-service/` changes.
  - `docs/developers.md`, the developer guide, and `scripts/e2e_sandbox.py`, an end-to-end check of both SDKs against a Core with a sandbox key. CI runs it against a local Core and the sandbox provider.
- **stardust-core 0.4.0:** keys on remediation, and sandbox mode.
  - `STARDUST_REMEDIATION_AUTH` = `off` (default), `optional` or `required`. With a key, quotes and orders need the new `remediation.write` scope (order status also accepts `reporting.read`), orders are recorded under the key's organization and user, and a key only sees its own orders. `subscriber_id` is optional with a key.
  - Sandbox keys (`POST /v1/admin/keys {..., "sandbox": true}`) and sandbox providers (`approve {"tier": ..., "sandbox": true}`). A sandbox key only gets quotes from sandbox providers, a live key only from live ones. Sandbox quotes, orders and certificates carry `"sandbox": true`, and sandbox order status says "Sandbox test order: no carbon was removed and no money moved."
  - Sandbox orders are left out of `/v1/admin/fees`. Usage sent with a sandbox key is flagged, left out of live and organization totals and OTLP export, and shown only to sandbox keys (their summaries say `"sandbox": true`). Sandbox providers aren't in `GET /v1/providers`.
  - `/healthz` adds `remediation_auth` and `providers: {live, sandbox}`.
  - Database schema v5: a `sandbox` column on `api_keys`, `events` and `orders`. Existing rows are live.
- **stardust-provider:** the mock provider is now the "Stardust Sandbox Provider (test only)", with project "Test reforestation (not real)" and certificates marked "SANDBOX — not a real removal". `Certificate` gains an optional `note`.
- **Deploy:** the `sandbox-provider` Compose service (internal only), `register-sandbox-provider.sh`, and `STARDUST_REMEDIATION_AUTH=required` in `.env.example`.
- **Hosting:** automatic deploys for core.aifore.org. `deploy/auto-deploy.sh` runs from a systemd timer every 10 minutes, deploys new commits on main once CI has passed on them, rebuilds only the services they change (after a fresh backup), checks health, and rolls back and alerts Slack on failure. `/healthz` (stardust-core) and `/ledger/healthz` (ledger) report the running commit as `"commit"`; all other health fields are unchanged. The daily `core-uptime` check now also fails when the server is more than a day behind a CI-passed change. CI shellchecks the deploy scripts.
- **Spec 1.7:** §21.10, grid flexibility telemetry. It defines how AI load curtailment capacity, response speed and compliance are measured and audited, with 19 field codes (`FEV`, `FMD`, `FDS`, `DET`, `FBL`, `BLV`, `FMT`, `LKG`, `FRB`, `FWI`, `D-FRL`, `D-FRT`, `D-FDR`, `D-FPR`, `D-FSD`, `D-FNR`, `D-FEC`, `D-FAV`, `D-FCR`), baseline rules and test-event and verification rules. New `docs/stardust-spec-v1.7.docx` and Telemetry Specification T1.6. `schema/` re-exported (218 field codes), and every package now declares spec 1.7. Proposed for public comment in RFC 0001 §6.1.
- **stardust-intel 0.1.0** (new, `intel/`): Data Center Intelligence (DCI) Phase 1 prototype, rebuilt to source its facilities from the Data Center Resource Ledger. Off by default and unpublished until the board signs off the allocation method and counsel reviews right of reply (`docs/TODO.md`).
  - `stardust-intel footprint` builds per-provider footprints from the ledger's facilities, the power plants linked to them and their on-site power observations, read from `https://core.aifore.org/ledger/v1/...` or, on the server, the ledger database. Every allocation is labelled estimated, and the caveats name each gap.
  - `stardust-intel eia-state` fetches a state's generation mix and reported CO₂ rate from the EIA Open Data API v2; tested against recorded responses.
  - `stardust-intel validate` runs in CI.
- **stardust-core:** optional DCI footprint overlay, `STARDUST_FOOTPRINT_FILE`. It adds an `fp:<provider>` grid for events with no region, tags those events `estimated`, and suffixes the methodology version (`0.2.0+dci-0.1.0`). Core refuses a footprint that points a provider at a grid it doesn't define. Unset, Core's responses are byte-for-byte unchanged.
- **stardust-mcp 0.1.0** (new, `mcp/`, Python 3.10+): the Subscriber reporting MCP server (spec §23.3).
  - Four read-only tools: `get_usage_summary`, `get_impact_summary`, `explain_metric`, `quote_credits` (carbon only, quote only).
  - Authenticated with Core API keys as bearer tokens. Every answer is limited to the key's organization and user.
  - Built on the official MCP Python SDK 2.x. Has its own CI job on Python 3.12.
- **stardust-core:** `GET /v1/auth/principal` returns the organization, user and scopes a key grants. It's refused while subscriber auth is off.
- Conformance: MCP servers built so far are checked against `schema/mcp-tools.json`, and tools not built yet are reported as a warning.
- **stardust-core 0.3.0:** subscriber API keys and tenant isolation (spec §23.6, MCP plan step M1). Off by default.
  - `STARDUST_SUBSCRIBER_AUTH` = `off`, `optional` or `required`.
  - Keys belong to an organization, and optionally one user in it, and carry §23.6 scopes.
  - With a key, `/v1/summary`, `/v1/summary/daily` and `GET /v1/events` are pinned to that organization and user. Asking for another returns `403 forbidden_scope`.
  - Admin endpoints: `POST /v1/admin/keys`, `GET /v1/admin/keys`, `POST /v1/admin/keys/{key_id}/revoke`.
  - `/healthz` reports `subscriber_auth` and counts `api_keys` rows.
- Database schema v4: the `api_keys` table, which stores only key hashes.
- **Browser extension:** the popup shows the same measures as the AIforE Token Cost Calculator. "Heat released" joins the main list for the last reply and the total. A "More detail" toggle holds the rest: what the indicator code means, water split into data-center cooling and power generation, the same electricity's CO₂ from natural gas, coal or oil (U.S. EIA 2023), and the young-forest area that would absorb the CO₂e (Gray, Whittier & Harmon 2016). Uses fields Core already returns; no Core change.

### Unchanged
- With the default `off`, every endpoint behaves exactly as before.
- Ingestion and remediation endpoints don't use keys yet. (Superseded: both can now require keys, `STARDUST_INGEST_AUTH` and `STARDUST_REMEDIATION_AUTH`.)

## spec-v1.4 (tag)

### Added
- Spec v1.4, the Telemetry Specification T1.2, and `docs/tools/stardust_telemetry_sync.py` for keeping them in sync.
- Generated `schema/spec-version.json`, `field-codes.json` and `mcp-tools.json`, exported from the spec.
- Architecture docs for the MCP interface (`docs/architecture/mcp.md`) and for time-of-use, embodied carbon and the hardware lifecycle (`docs/architecture/time-embodied-lifecycle.md`).
- Planned OpenTelemetry mappings (§11.5) in `schema/otel-attributes.md`.
- **stardust-core 0.2.0:**
  - `GET /healthz` reports `spec_version`.
  - Exported spans and metrics carry the resource attribute `stardust.spec.version`.
- Every package declares the spec version it implements: `[tool.stardust] spec_version` in `pyproject.toml`, `"stardust": {"specVersion"}` in `package.json`.
- Conformance tests (`middleware/tests/test_conformance.py`):
  - Provider telemetry fields must match the spec's names and units.
  - Every package must declare the current spec version.
  - A coverage report of the spec's field codes not implemented yet (a warning, not a failure).
  - An MCP tool-set check, skipped until the servers exist.

### Changed
- **stardust-core:** the FastAPI app version now comes from the package version.
- `middleware/tests/test_schema.py` loads only files that declare `$schema`, so the generated data files aren't treated as JSON Schemas.

### Unchanged
- Methodology stays at v0.2. No figures change.
- The API responses, event schema and database schema, apart from the added `spec_version` field in `/healthz`.

## Before this changelog

Merged pull requests up to spec v1.2, all at package version 0.1.0:

- v0.1 scaffold: schema, Core, the Remediation Provider SDK and the browser extension (#1)
- OpenTelemetry receiver and exporter (#4); gRPC receiver and metrics (#5)
- Claude support in the browser extension (#6, #7)
- SQLite store (#8)
- macOS service install (#9)
- Broker fees (#10), renamed the tech operations fee (#12)
- Spec v1.2 docs (#11)
- Water split and heat telemetry, methodology 0.2 (#13)
- Technical architecture diagram (#14)
