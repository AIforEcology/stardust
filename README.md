# Project Stardust

> **About the names:** Project Stardust is AIforE's internal code name for this work, which is why this repository and many of its packages are called `stardust`. Our open-source products are the [Omnigauge Suite](https://aifore.org/omnigauge.html), which includes the Stargrain AI app extensions.

**The open-source code behind the Omnigauge Suite.** It meters AI and cloud usage. Wherever a token is generated or a query runs, it records what was used, what it cost, and what it cost the planet (electricity, CO₂e, water). It shows the result as a compact code such as `B2-M`, and it can route residual emissions to vetted carbon-removal providers. The [Stargrain browser extension](subscriber-client/browser-extension/), the AIforE Subscriber Plugin, is its first public app.

A project of [AI for Ecology](https://aifore.org). See the [spec (v1.4) and summary](docs/).

## How it fits together

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="stardust-technical-architecture-dark.png">
  <img src="stardust-technical-architecture.png" alt="Stardust technical architecture: subscriber-side clients (chat plugin, browser extension, cloud and infra agent, database agent, and an EAC marketplace plugin) send events through the ingestion API (REST and gRPC) to the middleware and telemetry core, which holds the Net Impact Ledger; three MCP servers (subscriber reporting, provider insights, operator lifecycle) query the core; provider drivers (direct air capture, point-source, nature-based, ocean-based) send verified telemetry through the provider driver interface; a subscriber credit path takes verified positive impact from the Net Impact Ledger through an EAC claim builder to environmental attribute certificate (EAC) marketplaces and registries, and returns credits and revenue to the subscriber.">
</picture>

The purple **subscriber credit path** is a design concept, not yet in the spec: an OS plugin that lets a subscriber earn environmental attribute certificates (EACs) for its own verified eco-positive actions, such as on-site renewables, heat reuse and water recycling. The diagrams are drawn by [`docs/tools/stardust_architecture_diagram.py`](docs/tools/stardust_architecture_diagram.py).

```
 subscriber-client/            middleware/                     providers-service/
 ───────────────────           ──────────────────────          ────────────────────
 browser extension  ──events─▶ Stardust Core                   Remediation Provider SDK
 chat connectors               · cost (litellm pricing)        · reforestation, blue carbon,
 infra SDKs                    · energy / CO₂e / water           DAC, biochar …
                   ◀─code───── · indicator code + job ID
                               · Remediation Broker ◀─────────▶ providers (vetted, tiered)
                   ──quotes──▶   (subscriber API)
                                          │
                               schema/  (the open standard all three share)
```

| Directory | What it is | Spec |
|---|---|---|
| [`schema/`](schema/) | Event schemas, Energy Source Codes and the versioned methodology factors | §5, §7, §8, §10.5, §11.5, §20, §21.7, §22.8 |
| [`middleware/`](middleware/) | Stardust Core: ingestion, enrichment and the remediation broker (Python/FastAPI) | §8–§11, §21.7, §22.8, §23 |
| [`subscriber-client/`](subscriber-client/) | Clients that capture usage: the Chrome/Edge extension (TypeScript), the Python and JavaScript SDKs, and the native apps for Windows, macOS, iPhone and Android ([design](docs/architecture/native-clients.md); shared Rust core built, apps planned) | §6, §12, §23.3 |
| [`providers-service/`](providers-service/) | The interface remediation providers implement, a mock provider, and carbon-capture telemetry models | §10.2, §20 |
| [`mcp/`](mcp/) | MCP servers for asking Stardust questions from AI assistants: Subscriber reporting for now (Python 3.10+) | §9.5, §23 |
| [`ledger/`](ledger/) | The Data Center Resource Ledger: an open, source-cited database of data centers and the power plants built for them, served at `core.aifore.org/ledger/` beside Core (Python/FastAPI, PostgreSQL + PostGIS). [Design](docs/architecture/ledger.md) | |
| [`intel/`](intel/) | Data Center Intelligence (DCI), Phase 1 prototype: builds per-provider footprints for Core from the ledger's facilities and EIA grid data. Off by default; not published until its [gates](docs/TODO.md) clear (Python) | |
| [`docs/`](docs/) | The product spec and summary | |

## Status: Phase 1, with SDKs for developers

**SDKs, v0.2 (MVP):** developers can meter their own app's AI usage against hosted Core with an API key, read back cost, energy, CO₂e, water and the indicator code, and try remediation with a sandbox key: `pip install aifore-stargrain` or `npm i @aifore/stargrain`. Start with the [developer guide](docs/developers.md).

The rest is the Phase 1 foundation (§16). The methodology factors are a **draft**, and some are placeholders awaiting review (see [`schema/README.md`](schema/README.md)). Core stores its data in a single SQLite file (see [the database design](docs/architecture/database.md)), and the extension's figures are estimates.

**Hosted Core is live in production** at [https://core.aifore.org](https://core.aifore.org/healthz), on Oracle Cloud with Docker Compose and Caddy. The browser extension's store build uses it by default. Check it with `curl -s https://core.aifore.org/healthz` (`"ok": true`, with ingest and subscriber auth `"required"`); a daily workflow watches it. Hosting and operations: [`deploy/`](deploy/).

## Where it's going

Spec v1.2 extends Stardust beyond carbon to **five impact dimensions** (carbon, electricity, water, heat and materials), matched like for like with renewable energy certificates, water restoration certificates, heat-reuse and recycling credits through registry and market connectors. It also splits carbon into lifecycle components (inference, facility, training, embodied hardware). The architecture and the step-by-step plan for building this without disrupting what already runs are in [`docs/architecture/impact-credits.md`](docs/architecture/impact-credits.md).

Spec v1.4 adds telemetry for **when** energy is used (time-of-use tariffs and carbon-aware load shifting), embodied carbon by hardware component, and a lifecycle record for each device from deployment through reuse and recycling ([`time-embodied-lifecycle.md`](docs/architecture/time-embodied-lifecycle.md)). It also defines an **MCP interface**: three servers that let people ask Stardust questions from Claude and other AI assistants. MCP never captures telemetry and never buys or retires credits; those stay on the ingestion and REST APIs ([`mcp.md`](docs/architecture/mcp.md)).

## Quick start

```bash
python3 -m venv ~/.venvs/stardust
~/.venvs/stardust/bin/pip install -e "middleware[dev]" -e "providers-service[dev]"
~/.venvs/stardust/bin/pytest middleware providers-service
cd middleware && ~/.venvs/stardust/bin/uvicorn stardust_core.main:app --port 8080
```

Then build and load the [browser extension](subscriber-client/browser-extension/).

## License

Code is licensed under the [Apache License 2.0](LICENSE). The pricing data in `middleware/data/` comes from [BerriAI/litellm](https://github.com/BerriAI/litellm) (MIT). The Stardust and AIforE names and the indicator visual language are trademarks, handled separately from the code license (§17.3).
