# Stardust schema

The open standard shared by every part of Stardust (spec §17.1). Anyone can emit or consume Stardust-compatible data by following these files.

| File | What it defines | Spec |
|---|---|---|
| [`usage-event.schema.json`](usage-event.schema.json) | A raw usage event a client sends to Core | §7 |
| [`enriched-event.schema.json`](enriched-event.schema.json) | The event after Core adds cost, impact, indicator code and job ID | §5, §7, §8 |
| [`esc.json`](esc.json) | Energy Source Codes and their fallback codes | §5.3.1–§5.3.2 |
| [`remediation.schema.json`](remediation.schema.json) | Provider registration, catalog, quotes and orders | §10.2–§10.5 |
| [`provider-telemetry.schema.json`](provider-telemetry.schema.json) | Carbon-capture provider telemetry, keyed by 3-letter field codes | §20 |
| [`otel-attributes.md`](otel-attributes.md) | How Stardust maps onto OpenTelemetry: `gen_ai.*` in, `gen_ai.*` + `stardust.*` out | §11 |
| [`factors/methodology-v0.3.json`](factors/methodology-v0.3.json) | **Current.** Versioned factors: energy per token, grid intensity and mix, water (on-site and off-site), heat, indicator thresholds, right-sizing weights | §5.1, §8, §21.4, §22 |
| [`factors/methodology-v0.2.json`](factors/methodology-v0.2.json) | An earlier factor set, kept for auditing. Same numbers as v0.3, but without model tiers for the GPT-5.6 Luna and Terra, GPT-6, Gemini 4 Carbon and Argon, and Claude Mythos families | §5.1, §8, §21.4, §22 |
| [`factors/methodology-v0.1.json`](factors/methodology-v0.1.json) | The first factor set, kept so events recorded with it can be audited. Same numbers, without heat | §5.1, §8, §21.4 |
| [`model-candidates.json`](model-candidates.json) | Models Core may suggest testing, per provider. A reviewed list, not a ranking | §21.5 |
| [`spec-version.json`](spec-version.json) | **Generated.** The spec version this repository implements, and counts of its field codes and MCP tools | all |
| [`field-codes.json`](field-codes.json) | **Generated.** Every field code the spec defines (every table with a Code column), with its name, unit and section. `D-` codes are derived | §5.3, §8.8, §20–§22 |
| [`mcp-tools.json`](mcp-tools.json) | **Generated.** Every MCP tool, grouped by server | §23 |

## Generated files

`spec-version.json`, `field-codes.json` and `mcp-tools.json` aren't JSON Schemas. They're data exported from the spec, and conformance tests compare the code against them. Don't edit them by hand: change the spec, then re-export (needs Python 3 and `lxml`):

```bash
python docs/tools/stardust_telemetry_sync.py export docs/stardust-spec-v1.8.docx schema/
```

Only the `generated` date changes when the spec hasn't.

## Methodology v0.1 is a draft

Every factor carries a citation. Entries marked `needs_verification` are placeholders until the board and technical contributors review them; don't present them as authoritative. In particular:

- **Indicator thresholds** (A–F grade, cost tier, volume class) are static placeholders. The spec calls for grading against a rolling benchmark once real usage data exists (§19).
- **Grid factors** are static annual averages for a few regions. The live path (Electricity Maps / WattTime, §8.6) will replace them.
- **Particulates and e-waste** are not modeled yet.

## Two v0.1 extensions to the spec

- **Cost tier `X`**: the indicator uses `X` when the model has no known price (e.g. `CX-M`). The spec only defines tiers 1–5.
- **Coal** has no Energy Source Code yet (§5.3.1), so coal generation in a grid mix is recorded as `FPP`.

## Job identifier

`job_sji` looks like `3F2A9C10-HYD-4E1A-9C3D-2B6F1A0E7C55`: a GUID shape whose second segment is the Energy Source Code. It is **not** an RFC 4122 UUID; `event_id` stays the standard UUID (§5.3).
