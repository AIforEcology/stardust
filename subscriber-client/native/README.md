# Stargrain native clients

> **About the names:** Project Stardust is AIforE's internal code name, which is why this repository is called `stardust`. The products are the [Omnigauge Suite](https://aifore.org/omnigauge.html), including the Stargrain AI app extensions.

Stargrain for the AI apps people use outside the browser: Windows, macOS, iPhone and Android, with Ubuntu and Debian Linux provisional. They show what the [browser extension](../browser-extension/) shows (cost, electricity, CO₂e, water, heat and the indicator code per AI reply), and add measured API usage, developer-tool telemetry and local models.

**Design:** [`docs/architecture/native-clients.md`](../../docs/architecture/native-clients.md), which covers the architecture, the capture path on each platform, the AI-company adapters, privacy and store policy, and the phased plan. A diagram of each app is in [`docs/architecture/native-apps.md`](../../docs/architecture/native-apps.md).

**Status: Phase 1 in progress.** Built so far:

| Part | What it is |
|---|---|
| [`crates/stargrain-core`](crates/stargrain-core/) | The shared core that every platform shell will use: reply detection, context accounting, token estimates, event building, per-app consent, an offline outbox, the Core client (with the extension's key rules) and the popup's display rules. No platform code. It reaches the network, disk and clock only through ports (`HttpTransport`, `KeyValueStore`, `Clock`) |
| [`crates/stargrain-gateway`](crates/stargrain-gateway/) | The local gateway on `127.0.0.1:4319`. An API proxy for Anthropic, OpenAI, Gemini and Ollama: requests and streamed responses pass through unchanged, and token usage is read from them (Measured). Plus an OTLP receiver (JSON or protobuf, optionally gzip) for the telemetry of Claude Code, Codex CLI and Gemini CLI. Loopback only; web pages and foreign hosts are refused; keys and bodies are never stored |
| [`crates/stargrain-platform`](crates/stargrain-platform/) | The core's ports on desktop: HTTP transport, local clock, where state lives |
| [`crates/stargrain-cli`](crates/stargrain-cli/) | `stargrain`, a diagnostic CLI on the core: register with a Core, send the Test sample, record measured usage from an API response, read your totals, run the gateway |
| [`apps/desktop`](apps/desktop/) | The desktop app (Tauri 2): tray badge, the popup's panel, the gateway switch. [README](apps/desktop/README.md) |
| [`../adapters/apps.json`](../adapters/apps.json) | One entry per AI product (Claude, ChatGPT, Gemini, then Copilot, Perplexity, Le Chat, Ollama): provider, where it appears on each platform, model-label parser, API format |
| [`../conformance/`](../conformance/) | Test vectors that the extension, the JS SDK and this core all pass, so they can't drift apart |

Still to do in Phase 1: signed installers, and live checks on Windows and macOS, including a real Claude Code, Codex and Gemini CLI session through the receiver. Then Phase 2: measuring the Claude and ChatGPT desktop apps.

## Build and test

Needs Rust 1.80 or newer.

```bash
cargo test                                    # unit tests, Meter tests, conformance vectors
cargo clippy --all-targets -- -D warnings
cargo build --release                         # target/release/stargrain
```

Release builds take the default Core from `STARDUST_API_BASE`, as the extension's store build does (`STARDUST_API_BASE=https://core.aifore.org cargo build --release`). Without it, the default is `http://localhost:8080`.

## The CLI

```bash
stargrain status                    # Core address and health, install ID, opt-ins, outbox
stargrain test                      # the popup's Test button
stargrain summary                   # Your total, with More detail
stargrain record openai gpt-5.6 100 20
curl … https://api.anthropic.com/v1/messages | stargrain extract     # measured usage from a response
stargrain apps                      # adapters, and which surfaces are verified
stargrain enable claude macos       # opt in to an app surface (native capture comes in Phase 2)
stargrain gateway                   # run the local gateway; prints the settings to point apps at it
stargrain --json summary            # any command, as JSON
```

### The gateway

```bash
stargrain gateway
ANTHROPIC_BASE_URL=http://127.0.0.1:4319/anthropic my-app      # measured from its API responses
```

| Route | Upstream | Usage read from |
|---|---|---|
| `/anthropic` | `api.anthropic.com` | `usage`, or `message_start` + `message_delta` when streaming |
| `/openai` | `api.openai.com` | `usage`; Responses API `response.completed`. Chat streams only with `stream_options.include_usage` |
| `/gemini` | `generativelanguage.googleapis.com` | `usageMetadata` (last chunk when streaming) |
| `/ollama` | `127.0.0.1:11434` | `prompt_eval_count`, `eval_count` |
| `POST /v1/logs` | (receiver) | OTLP/HTTP logs in JSON or protobuf, with the gateway's bearer token: Claude Code's `api_request`, Codex CLI's completed `codex.sse_event` and Gemini CLI's `gemini_cli.api_response` ([spec §4.3](../../docs/architecture/native-clients.md#43-developer-tools)) |

Streams are passed through as they arrive, flushed per chunk. Use the proxy or the telemetry for a coding tool, not both, or its usage is counted twice. `stargrain gateway` prints the settings for each app and tool, including Codex's `config.toml` entry. The event and attribute names were read from each tool's source code; the receiver's tests use OTLP payloads made with the official OpenTelemetry protobuf bindings (`crates/stargrain-gateway/tests/data/`).

State (Core address, key, opt-ins, running totals, outbox) is kept in one file, readable only by you: `$STARGRAIN_HOME/state.json`, or by default `%APPDATA%\Stargrain` on Windows, `~/Library/Application Support/Stargrain` on macOS and `~/.config/stargrain` on Linux.

Checked against a local Core (2026-11-30), with self-registration off and with keys required:

- Through the gateway: a streamed Anthropic reply from a stand-in API, and a Claude Code telemetry record, both reached Core as Measured events. A request with a web page's `Origin` was refused
- An OTLP protobuf export holding Claude Code, Codex CLI and Gemini CLI events became four Measured events in Core (2026-12-01), and the CLI's key was labelled "cli install"

- Test sample, measured records and the summary
- An Anthropic response with cache reads counted as 6,200 tokens in, Measured
- A key revoked by the operator stops sending and never re-registers
- An event recorded while Core was down waits in the outbox and is sent once Core is back

## Privacy

The same rules as the extension: character counts or measured token counts, the model and the time. Never message text, window titles, conversation IDs, API keys or request bodies. No type in the core has a field for text. Events carry a client-made `event_id`, so a resend after a lost answer is stored once.
