# Stargrain native clients

> **About the names:** Project Stardust is AIforE's internal code name, which is why this repository is called `stardust`. The products are the [Omnigauge Suite](https://aifore.org/omnigauge.html), including the Stargrain AI app extensions.

Stargrain for the AI apps people use outside the browser: Windows, macOS, iPhone and Android, with Ubuntu and Debian Linux provisional. They show what the [browser extension](../browser-extension/) shows (cost, electricity, CO₂e, water, heat and the indicator code per AI reply), and add measured API usage, developer-tool telemetry and local models.

**Design:** [`docs/architecture/native-clients.md`](../../docs/architecture/native-clients.md), which covers the architecture, the capture path on each platform, the AI-company adapters, privacy and store policy, and the phased plan.

**Status: Phase 0.** Built so far:

| Part | What it is |
|---|---|
| [`crates/stargrain-core`](crates/stargrain-core/) | The shared core that every platform shell will use: reply detection, context accounting, token estimates, event building, per-app consent, an offline outbox, the Core client (with the extension's key rules) and the popup's display rules. No platform code. It reaches the network, disk and clock only through ports (`HttpTransport`, `KeyValueStore`, `Clock`) |
| [`crates/stargrain-cli`](crates/stargrain-cli/) | `stargrain`, a diagnostic CLI on the core: register with a Core, send the Test sample, record measured usage from an API response, read your totals |
| [`../adapters/apps.json`](../adapters/apps.json) | One entry per AI product (Claude, ChatGPT, Gemini, then Copilot, Perplexity, Le Chat, Ollama): provider, where it appears on each platform, model-label parser, API format |
| [`../conformance/`](../conformance/) | Test vectors that the extension, the JS SDK and this core all pass, so they can't drift apart |

Next: Phase 1, a local gateway for measured API usage, an OTLP receiver for Claude Code, Codex and Gemini CLI, and the Tauri desktop app for Windows and macOS.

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
stargrain --json summary            # any command, as JSON
```

State (Core address, key, opt-ins, running totals, outbox) is kept in one file, readable only by you: `$STARGRAIN_HOME/state.json`, or by default `%APPDATA%\Stargrain` on Windows, `~/Library/Application Support/Stargrain` on macOS and `~/.config/stargrain` on Linux.

Checked against a local Core (2026-11-30), with self-registration off and with keys required:

- Test sample, measured records and the summary
- An Anthropic response with cache reads counted as 6,200 tokens in, Measured
- A key revoked by the operator stops sending and never re-registers
- An event recorded while Core was down waits in the outbox and is sent once Core is back

## Privacy

The same rules as the extension: character counts or measured token counts, the model and the time. Never message text, window titles, conversation IDs, API keys or request bodies. No type in the core has a field for text. Events carry a client-made `event_id`, so a resend after a lost answer is stored once.
