# Stardust subscriber clients

Everything that captures usage or consumes Stardust on a subscriber's behalf (spec §9.1, §12).

| Client | Status |
|---|---|
| [`browser-extension/`](browser-extension/) | v0.1: Chrome/Edge, Manifest V3 |
| Subscriber reporting MCP server, the Claude connector (§12.2, §23.3) | v0.1 in [`mcp/`](../mcp/): four read-only tools with Core keys. OAuth for claude.ai connectors is planned |
| [`sdk-python/`](sdk-python/) | v0.2, `aifore-stargrain` on PyPI: Anthropic, OpenAI and Gemini API metering (measured tokens), API keys, results and sandbox remediation |
| [`sdk-js/`](sdk-js/) | v0.2, `@aifore/stargrain` on npm: the same for Node.js / TypeScript |
| Database driver wrappers and the reverse-proxy sidecar (§9.1, §12.8) | Planned |
| Firefox and Safari builds (§12.6–§12.7) | Planned |
| [`native/`](native/): Windows, macOS, iPhone and Android apps (Linux provisional) | Phase 0: the shared Rust core and a diagnostic CLI. [Design](../docs/architecture/native-clients.md) |
| [`adapters/`](adapters/) | One entry per AI product, shared by every client |
| [`conformance/`](conformance/) | Test vectors the extension, the JS SDK and the native core all pass |

Developers: start with [`docs/developers.md`](../docs/developers.md).
