# Native clients: Stargrain for Windows, macOS, iPhone and Android (Linux provisional)

How Stargrain brings what the browser extension shows (cost, electricity, CO₂e, water, heat and the indicator code for each AI reply) to the AI apps people use outside the browser: desktop apps, mobile apps, developer tools and their own API traffic. The design shares one core across every platform and puts each AI company and each operating system behind its own adapter. Spec references: §2 (product layers), §3.1 (chat apps), §8.3 (confidence tiers), §9.5 (APIs vs MCP), §12 (porting), §14.1 (privacy), RFC 0001 §3.1–§3.2 (edge and workstation profiles, buffered export).

**Status:** Draft v0.1, 2026-11-30. Phase 0 is built: the shared Rust core and a diagnostic CLI (`subscriber-client/native/`), the shared AI-app adapter file (`subscriber-client/adapters/`), and test vectors that the extension, the JS SDK and the Rust core all pass (`subscriber-client/conformance/`). The CLI was checked against a local Core with self-registration off and with keys required: registration, the Test sample, measured events from an API response, the summary, a revoked key, and an event sent after Core came back. **Phase 1 is under way:** the local gateway (API proxy for Anthropic, OpenAI, Gemini and Ollama, with streaming, plus an OTLP receiver, JSON or protobuf, for Claude Code, Codex CLI and Gemini CLI), and the Tauri desktop app (tray badge, the popup's panel, gateway switch). Both have been checked on Linux against a local Core; Windows and macOS are built in CI. Everything after Phase 1 is a plan. The diagrams are Mermaid; per-app diagrams are in [`native-apps.md`](native-apps.md).

**Contents**

1. [Goals and constraints](#1-goals-and-constraints)
2. [What the extension does today, and the native equivalent](#2-what-the-extension-does-today-and-the-native-equivalent)
3. [Architecture: one core, ports and adapters](#3-architecture-one-core-ports-and-adapters)
4. [Capture paths by platform](#4-capture-paths-by-platform)
5. [AI-company adapters](#5-ai-company-adapters)
6. [Platform shells](#6-platform-shells)
7. [Workflows](#7-workflows)
8. [Data model and Core API](#8-data-model-and-core-api)
9. [Privacy, permissions and store policy](#9-privacy-permissions-and-store-policy)
10. [Repository layout, build and release](#10-repository-layout-build-and-release)
11. [Phased plan](#11-phased-plan)
12. [Decisions](#12-decisions)
13. [Risks and known limits](#13-risks-and-known-limits)

## 1. Goals and constraints

| Goal | How the design meets it |
|---|---|
| **Parity, then more.** Native users see everything the extension shows: the last reply, their totals, the indicator code, **More detail**, capture status and the Test button | Every popup feature has a native equivalent ([§2](#2-what-the-extension-does-today-and-the-native-equivalent)). Native clients add measured API usage, developer-tool telemetry, local models and history |
| **One core, written once** | Reply detection, context accounting, token estimates, event building, consent, the offline outbox, the Core client and the display rules all live in one Rust crate, `stargrain-core`, used by every platform ([§3](#3-architecture-one-core-ports-and-adapters)) |
| **An adapter per AI company** | Each AI product (Claude, ChatGPT, Gemini, then Copilot, Perplexity, Le Chat and local runtimes) is one entry in a shared data file, plus at most a small parser in the core ([§5](#5-ai-company-adapters)) |
| **A port per operating system** | Capture and display are interfaces (ports). Windows, macOS, Linux, Android and iOS each implement them with their own APIs ([§4](#4-capture-paths-by-platform), [§6](#6-platform-shells)) |
| **Never send what people write** | The same rule as the extension (§14.1): counts and the model name only. Text is read inside the capture adapter, measured and dropped there. The fingerprint hash never leaves the device |
| **Measure only with consent** | Off by default, switched on **per app and per surface** |
| **Be honest about accuracy** | Every event carries its tier: **Measured** where an API or tool reports tokens, **Estimated** where we count characters (§8.3) |
| **Work offline** | Events wait in a local outbox and keep the time the energy was used, not the time they were sent (RFC 0001 §3.2) |
| **Pass store review** | No screen recording, no network interception, no remote code. Capture paths a store may refuse are kept in a separate build ([§9.3](#93-store-policy)) |
| **Linux without a rewrite** | The core and the desktop shell are cross-platform from day one. Linux needs only its accessibility adapter and packaging ([§11](#11-phased-plan), Phase 5) |

## 2. What the extension does today, and the native equivalent

| Extension feature (`subscriber-client/browser-extension/`) | Where it lives today | Native equivalent | Shared in the core? |
|---|---|---|---|
| Per-site opt-in, off by default | `settings.ts`, popup switch | Per-app, per-surface opt-in (for example "Claude desktop app" and "Claude API" separately) | Yes: `consent` |
| Counts only, never text | `content.ts`, `turns.ts` | Capture adapters hand the core **counts and element IDs**, never text | Rule in the core API: there is no text field to fill |
| Finished and new replies only | `tracker.ts` (`ReplyTracker`) | Same state machine, fed by accessibility trees instead of the DOM | Yes: `tracker`, same test vectors |
| Running context total per conversation, hidden-turn estimate | `context.ts` | Same, with the conversation key from the adapter (window and conversation ID) | Yes: `context` |
| No double counting of re-rendered replies | `context.ts` `fingerprint` | Same FNV-1a fingerprint, computed in the capture adapter | Yes: `context::fingerprint` (identical output to the TypeScript version) |
| Model detection | `sites.ts` parsers | Same parsers, chosen by the adapter file | Yes: `adapters` |
| 4 characters per token, Estimated tier | `estimate.ts` | Same; Measured tokens wherever an API or tool reports them | Yes: `estimate` |
| Install registration, keys per Core, one re-register on 401, revoked keys stay revoked | `settings.ts` `coreFetch` | Same rules | Yes: `client` |
| Self-hosted Core only with explicit consent | Popup + `chrome.permissions` | A confirmation dialog; `https` required except for localhost | Yes: `settings` validation |
| Toolbar badge: grade + cost tier, colored by grade | `background.ts`, `format.ts` | macOS menu-bar text, Windows and Linux tray icon overlay, Android Quick Settings tile and widget, iOS widget | Yes: `format::badge_text`, `grade_color` |
| Popup: last reply, your total, **More detail** (code spelled out, water split, fossil comparison, young-forest area) | `popup.ts`, `format.ts` | Panel from the tray or menu bar; main screen on mobile | Yes: `format` (same constants as the Token Cost Calculator) |
| Tab status ("Measuring this tab: 3 new replies sent") | `content.ts` `stargrain:status` | Per-app capture status ("Measuring Claude desktop: 3 new replies sent", or "Accessibility permission needed") | Yes: `meter` status |
| Test button | `background.ts` `TEST_SAMPLE` | Same fixed sample, same path | Yes: `meter::TEST_SAMPLE` |
| Popup wording: labels, "unknown (model not priced yet)", the status lines | `popup.ts` | Same text in every shell | Yes: `format::event_rows`, `summary_rows`, `more_detail` |
| Take action (coming soon) panel | `popup.ts` | Same | Display only |

What native clients add:

| Addition | Why the extension can't | Tier |
|---|---|---|
| Measured API usage through a local gateway (any app that lets you set its API address: IDEs, agents, scripts) | Browsers can't see other apps' API calls | Measured |
| Developer tools: Claude Code, Codex CLI and Gemini CLI send OpenTelemetry to the gateway's local OTLP receiver | Not browser traffic | Measured |
| Local models (Ollama, LM Studio, llama.cpp) through the gateway, later with device energy counters (RAPL, IOKit, Windows energy estimation) | Not browser traffic | Measured tokens; device energy Modeled, then Measured |
| Native desktop and Android AI apps (Claude, ChatGPT, Gemini, Copilot apps) | No DOM to read | Estimated |
| History: daily totals (`GET /v1/summary/daily`), offline outbox | Popup is short-lived | — |
| Reporting inside the AI app: the Subscriber reporting MCP server as a Claude Desktop bundle, a ChatGPT app, a Gemini CLI extension | Separate surface (§9.5) | — |

## 3. Architecture: one core, ports and adapters

The design is hexagonal: a core that knows nothing about any operating system or AI company, surrounded by **ports** (interfaces the core defines) and **adapters** (implementations per OS and per AI company).

```mermaid
flowchart LR
  subgraph Capture["Capture adapters (driving)"]
    WEB["Browser extension<br/>(DOM, TypeScript today)"]
    AXD["Desktop accessibility<br/>Windows UIA · macOS AX · Linux AT-SPI"]
    AXA["Android AccessibilityService"]
    SHARE["Share sheet / share intent<br/>(iOS, Android)"]
    GW["Local gateway<br/>API proxy on 127.0.0.1"]
    OTLP["OTLP receiver<br/>Claude Code · Codex · Gemini CLI"]
  end
  subgraph Core["stargrain-core (Rust)"]
    AD["AI-app adapters<br/>(apps.json + parsers)"]
    TR["ReplyTracker"]
    CX["Context accounting<br/>+ token estimate"]
    EB["Event builder<br/>(tier, source layer)"]
    CO["Consent"]
    OB["Outbox"]
    CC["Core client<br/>installs · events · summary"]
    FM["Display rules<br/>badge · More detail"]
  end
  subgraph Driven["Driven ports"]
    HT["HttpTransport"]
    KV["KeyValueStore"]
    CL["Clock"]
  end
  subgraph Shells["Platform shells (presenters)"]
    TAU["Tauri 2 desktop<br/>Windows · macOS · Linux"]
    AND["Android<br/>Kotlin + Compose"]
    IOS["iOS<br/>SwiftUI + Safari extension + widgets"]
  end
  AXD --> TR
  AXA --> TR
  SHARE --> CX
  GW --> EB
  OTLP --> EB
  TR --> CX --> EB
  AD --> EB
  CO --> EB --> OB --> CC
  CC --> HT
  OB --> KV
  CO --> KV
  EB --> CL
  CC --> FM --> Shells
  CC -- "HTTPS" --> CORE["Stargrain Core<br/>(core.aifore.org or self-hosted)"]
  WEB -- "same rules, same test vectors" --- Core
```

### 3.1 Why Rust for the core

| Option | For | Against | Verdict |
|---|---|---|---|
| **Rust core** + UniFFI (Swift, Kotlin) + Tauri (desktop) | Runs in-process everywhere: an Android accessibility service, an iOS share extension and a desktop tray app all call it directly, with no JavaScript engine in the background. The gateway needs a fast, small network service, which Rust does well. Compiles to WebAssembly if the extension later wants it | A second implementation of logic the extension has in TypeScript | **Chosen.** Shared test vectors keep the two in step ([§10.2](#102-keeping-the-extension-and-the-core-in-step)) |
| TypeScript core reused from the extension | No port needed | Needs a JS runtime inside Android and iOS background extensions, where memory and lifetime limits are tight; weak fit for the gateway | Rejected |
| Flutter or React Native for everything | One UI codebase | Capture needs system extensions (accessibility services, Safari extensions, widgets) that these frameworks wrap poorly; the logic still needs a native home | Rejected for capture; not needed for the small UI |
| Native per platform, no shared core | Best platform fit | Five copies of the tracker, the context rules and the key-revocation rules, drifting apart | Rejected |

### 3.2 Ports

| Port | Direction | Implemented by |
|---|---|---|
| `Observation` input (`Meter::observe`) | Capture → core | Accessibility adapters: turns in order, each with a stable element ID, kind (user or reply), character count, streaming flag and fingerprint |
| `Meter::record_measured` | Capture → core | Gateway and OTLP receiver: provider, model, measured tokens |
| `Meter::record_shared` | Capture → core | Share sheet and share intent: character counts of a conversation the user shared on purpose |
| `HttpTransport` | Core → OS | `ureq` on desktop and CLI; the platform's URL stack on mobile (so system proxies and VPNs work) |
| `KeyValueStore` | Core → OS | JSON file on desktop and CLI; `SharedPreferences`/DataStore on Android; app-group `UserDefaults` on iOS (so the share and Safari extensions see the same settings) |
| `Clock` | Core → OS | System clock with the local UTC offset |
| Presenter | Core → shell | Each shell renders the core's `PanelModel` (badge, last reply, totals, More detail, status). The shell decides layout, never the numbers or wording |

The core never touches the network, disk or screen except through these ports, so all of it is unit-tested on Linux in CI.

## 4. Capture paths by platform

Each row is one way usage reaches the core. A platform uses every path that is available to it.

| Path | Windows | macOS | Linux (provisional) | Android | iPhone / iPad | Tier |
|---|---|---|---|---|---|---|
| **Browser extension** (existing) | Chrome, Edge, Firefox | Chrome, Edge, Firefox, Safari | Chrome, Firefox | Firefox, Edge | Safari (Safari Web Extension, §12.7) | Estimated |
| **Accessibility capture of native AI apps** | UI Automation | Accessibility API (AXUIElement) | AT-SPI | AccessibilityService | Not possible: iOS doesn't let one app read another | Estimated |
| **Local gateway** (API proxy, opt-in per app by setting its API address) | ✅ | ✅ | ✅ | — (phones rarely run API clients) | — | Measured |
| **OTLP receiver** for developer tools | ✅ | ✅ | ✅ | — | — | Measured |
| **Local models** via the gateway | Ollama, LM Studio | Ollama, LM Studio | Ollama, llama.cpp | — | — | Measured tokens |
| **Share sheet / share intent** ("Share to Stargrain" from a chat app) | — | — | — | ✅ | ✅ | Estimated, one-off |
| **In-app reporting** over MCP (questions, not metering, §9.5) | Claude Desktop bundle, ChatGPT app | Same | Same | Connectors set up on the web carry over to the mobile apps | Same | — |

### 4.1 Accessibility capture

Native AI apps draw their transcript with UI toolkits that publish an accessibility tree for screen readers. A capture adapter walks that tree for the app the user switched on, finds the turns using the adapter's **signatures** (the accessibility equivalent of CSS selectors), and hands the core counts. It is the same idea as the content script, with the same weaknesses: signatures drift when an app is redesigned, and they fail silently, so the capture status line ([§2](#2-what-the-extension-does-today-and-the-native-equivalent)) is required from the first release.

| OS | API | Permission the user grants | Notes |
|---|---|---|---|
| Windows | UI Automation (`IUIAutomation`, via the `windows` crate) | None beyond install | Electron apps (Claude desktop) expose their Chromium tree; native WinUI apps expose UIA directly |
| macOS | `AXUIElement` | System Settings → Privacy & Security → Accessibility | Electron apps need `AXManualAccessibility` set on the app element before they publish a full tree |
| Linux | AT-SPI over D-Bus | None on most desktops | Provisional; few AI vendors ship Linux desktop apps today |
| Android | `AccessibilityService` limited to the opted-in packages (`packageNames` in the service config) | Settings → Accessibility, plus Stargrain's own disclosure screen | Play policy risk, see [§9.3](#93-store-policy) |

Polling follows the extension: once a second while the app's window is focused or visible, never when it isn't.

### 4.2 Local gateway

A small HTTP service on `127.0.0.1` that forwards requests unchanged to the real API and reads the `usage` block from each response, including streamed (SSE) responses. Users opt in per app by pointing it at the gateway, for example `ANTHROPIC_BASE_URL=http://127.0.0.1:4319/anthropic`. It reuses the SDKs' extraction rules (`sdk-js/src/extract.ts`), ported to the core as `extract`, so the gateway and the SDKs agree on Anthropic cache tokens, OpenAI reasoning tokens and Gemini thinking tokens.

Rules:

- **Never a man-in-the-middle.** No root certificate is installed and no traffic is intercepted. Only apps the user points at the gateway go through it.
- **The user's API key passes through and is never stored or logged.** Request and response bodies are never stored.
- It listens only on loopback, with a per-install token for the OTLP receiver.

### 4.3 Developer tools

Claude Code, OpenAI's Codex CLI and Gemini CLI can export OpenTelemetry, including token counts. The gateway's OTLP receiver (`/v1/logs` on loopback, OTLP/HTTP in JSON or protobuf, optionally gzip) turns each tool's per-response event into a Measured event; `/v1/metrics` and `/v1/traces` are accepted and ignored. The event and attribute names were read from each tool's source code (2026-12-01):

| Tool | Event | Tokens in | Tokens out | Provider |
|---|---|---|---|---|
| Claude Code 2.1.333 | `api_request` | `input_tokens` + `cache_read_tokens` + `cache_creation_tokens` | `output_tokens` | anthropic |
| Codex CLI | `codex.sse_event` with `event.kind` = `response.completed` | `input_token_count` (includes cached) | `output_token_count` (includes reasoning) | openai |
| Gemini CLI | `gemini_cli.api_response` | `input_token_count` + `tool_token_count` | `output_token_count` + `thoughts_token_count` | google |

These match the counting rules for the APIs themselves (§4.2). Only the model and the counts are read; other attributes, such as user IDs and emails that some tools log, are ignored and never stored. A tool sent through both the API proxy and its telemetry would be counted twice, so the setup guide tells users to pick one. The desktop app connects these tools itself (§4.4). The spec's Gemini CLI extension (§12.4) is built on the same receiver.

### 4.4 Works out of the box

Someone who installs the desktop app shouldn't have to edit config files or environment variables. So:

- **The gateway is on** unless the user switches it off, and a release build sets itself to start at login on first run (once, so a user who turns that off in the system settings stays off).
- **Installed coding tools are connected automatically** at launch and every two minutes after, so a tool installed after Stargrain is picked up without a restart (files are only rewritten when something changed). `stargrain_gateway::connect` writes the gateway's OTLP address and per-install token into each tool's own settings file, read from each tool's source (2026-12-01):

  | Tool | File | What Stargrain writes |
  |---|---|---|
  | Claude Code | `~/.claude/settings.json` | `env`: `CLAUDE_CODE_ENABLE_TELEMETRY`, `OTEL_LOGS_EXPORTER`, `OTEL_EXPORTER_OTLP_LOGS_ENDPOINT`, `OTEL_EXPORTER_OTLP_LOGS_HEADERS`, plus `STARGRAIN_ADDED` listing the keys it added |
  | Codex CLI | `~/.codex/config.toml` | An `[otel]` table between `# >>> Stargrain` and `# <<< Stargrain` marker comments, appended at the end |
  | Gemini CLI | `~/.gemini/settings.json` | `telemetry`: local target, endpoint, protocol, `otlpHeaders`, and `logPrompts: false` |

- **Each tool has its own switch in the panel.** Switching one off (or the whole gateway) removes exactly what Stargrain wrote and is remembered, so the next launch doesn't add it back. `stargrain connect` and `stargrain disconnect` do the same from the CLI.
- **Leave the user's own setup alone.** A tool that already sends telemetry somewhere else is shown as such and not touched; a settings file that can't be parsed (for example JSON with comments) is never rewritten. Writes go through a temporary file and a rename.
- **Only telemetry is automatic.** When Stargrain isn't running, a tool's telemetry export just fails quietly. API addresses (`ANTHROPIC_BASE_URL` and the like) are never set automatically, because an app pointed at a gateway that isn't running stops working; they stay as copyable settings for developers.

Consent: installing a usage meter is the user's choice to measure, and only token counts and model names are read (§4.3, §9.1). The panel says which tools are being measured, with an off switch next to each. This differs from screen capture of native AI apps (§4.1), which stays off until switched on per app and surface. Sessions already open when a tool is connected start counting after a restart.

## 5. AI-company adapters

One AI product = one entry in `subscriber-client/adapters/apps.json`. The file holds everything about the product that isn't logic: who makes it, which provider prices it, where it appears on each platform, which parser turns its model label into an API model ID, and which API format its developer traffic uses.

```json
{
  "id": "claude",
  "name": "Claude",
  "company": "Anthropic",
  "provider": "anthropic",
  "model_parser": "claude_label",
  "surfaces": {
    "web": { "hosts": ["claude.ai"], "verified": "2026-10-21" },
    "macos": { "bundle_id": "com.anthropic.claudefordesktop", "verified": null },
    "windows": { "process": "claude.exe", "verified": null },
    "android": { "package": "com.anthropic.claude", "verified": null }
  },
  "api": { "format": "anthropic", "hosts": ["api.anthropic.com"] }
}
```

- **Parsers** are named functions in the core (`claude_label`, `chatgpt_slug`, `gemini_mode`), so the data picks one and the code stays reviewed and tested. A new AI company with an unusual label needs one new parser and its test vectors.
- **Signatures** for accessibility capture are added per surface in Phase 2 (role, identifier and attribute patterns), with a `verified` date like the extension's selectors. `verified: null` means not yet checked on a live app; the core refuses to capture on a surface until it is verified.
- **Bundled, not downloaded.** Adapters ship inside each release, as the extension's do, so there is no remote code or remote configuration to review. Signed adapter updates between releases were considered and deferred ([§12](#12-decisions), decision 3).
- Launch set: Claude, ChatGPT, Gemini (the extension's three). Next, from spec §3.1: Microsoft Copilot, Perplexity, Mistral Le Chat. API-only entries: Ollama and LM Studio (local), plus the three API formats.

## 6. Platform shells

The shells are thin: each renders the core's panel model, owns the OS permissions and hosts the capture adapters.

A diagram of each app as built (desktop, CLI and gateway, Android, iOS) is in [`native-apps.md`](native-apps.md).

| Platform | Shell | Badge equivalent | Panel | Capture hosted | Distribution |
|---|---|---|---|---|---|
| Windows 10/11 | Tauri 2 (Rust + WebView2) | Tray icon with the grade color and code | Tray flyout: the extension popup's layout, same CSS | UIA adapter, gateway, OTLP receiver | MSIX in the Microsoft Store, plus signed MSI on GitHub Releases |
| macOS 13+ | Tauri 2 (WKWebView) | Menu-bar item showing the code, e.g. `B2` | Menu-bar popover | AX adapter, gateway, OTLP receiver | Notarized DMG on GitHub Releases; Mac App Store later (sandboxing limits the AX adapter, [§9.3](#93-store-policy)) |
| Linux (provisional: Ubuntu 22.04+, Debian 12+) | Tauri 2 (WebKitGTK) | Tray icon (AppIndicator) | Same | AT-SPI adapter (Phase 5), gateway, OTLP receiver | `.deb`, AppImage; Flatpak and an apt repository later |
| Android 10+ | Kotlin + Jetpack Compose, core via UniFFI | Quick Settings tile and home-screen widget | Main screen | AccessibilityService, share target | Google Play (store build), GitHub Releases and F-Droid (full build) |
| iOS / iPadOS 17+ | SwiftUI, core via UniFFI (XCFramework) | Home-screen and Lock Screen widgets | Main screen | Safari Web Extension, share extension | App Store |

The desktop panel reuses the extension popup's HTML and CSS, so the three desktop systems look like the extension. Mobile screens follow each platform's own design, using the same wording from the core.

## 7. Workflows

### 7.1 Measuring a reply in a native AI app (desktop or Android)

```mermaid
sequenceDiagram
  autonumber
  actor User
  participant App as AI app (e.g. Claude desktop)
  participant AX as Accessibility adapter
  participant Core as stargrain-core (Meter)
  participant KV as KeyValueStore
  participant SC as Stargrain Core
  User->>App: sends a message
  loop every 1 s while the app is visible
    AX->>App: read accessibility tree (adapter signatures)
    AX->>AX: per turn: element ID, kind, chars, streaming, fingerprint (text dropped here)
    AX->>Core: observe(app, conversation, turns)
    Core->>Core: ReplyTracker: finished and new?
  end
  Core->>KV: running total for this conversation
  Core->>Core: input = prior + user chars, then tokens = ceil(chars / 4)
  Core->>Core: consent still on? build event (Estimated)
  Core->>KV: outbox.push(event)
  Core->>SC: POST /v1/events (Bearer key)
  SC-->>Core: enriched event
  Core-->>AX: panel model: badge "B2", last reply, status
```

### 7.2 Measured API usage through the gateway

```mermaid
sequenceDiagram
  autonumber
  participant IDE as App using an API (IDE, agent, script)
  participant GW as Local gateway (127.0.0.1)
  participant API as AI company API
  participant Core as stargrain-core
  participant SC as Stargrain Core
  IDE->>GW: POST /anthropic/v1/messages (user's API key)
  GW->>API: same request, unchanged
  API-->>GW: response or SSE stream
  GW-->>IDE: same response, streamed through
  GW->>Core: record_measured(extract(usage))
  Core->>SC: POST /v1/events (source infra_agent, tokens_estimated false)
```

### 7.3 Offline and revoked keys

Events go to the outbox first and are removed only after Core accepts them. When Core is unreachable they wait, with their original timestamps, up to 1,000 (oldest dropped first, and the panel says so).

- **Sent once.** The client gives each event an `event_id` when it's captured, and Core stores an ID only once, so resending after a lost answer can't double count.
- **One outbox per Core**, like one key per Core: switching Core addresses never sends events captured for one Core to another.
- **The user is set at send time.** With a key, the client leaves `user_id` out and Core records the event under the key's user. Core refuses an event that names a different user (`403`), so stamping the ID at capture would lose every event queued before a re-registration. A Core that issues no keys gets the local ID.
- **Refused events don't block the rest.** An event Core rejects as invalid (a `4xx` other than `401`, `403`, `408` and `429`) is dropped and reported; auth failures, timeouts and rate limits keep it for later.
- **Revoked keys.** A `401` with `key_revoked: true` stops sending and shows the extension's message; the outbox is kept but not sent, and the install never re-registers on its own (extension design §3.6).

## 8. Data model and Core API

Native clients use the same three endpoints as the extension: `POST /v1/installs`, `POST /v1/events`, `GET /v1/summary` (plus `GET /v1/summary/daily` for history). Each native install registers on its own and gets its own key and user ID, exactly like an extension install, and names its client in the registration (`{"client": "desktop"}`), so its key is labelled "desktop install". The only Core change Phase 1 needed was accepting that optional body; older Cores ignore it.

Event fields are unchanged (`schema/usage-event.schema.json`). How each path fills `source_layer` and `tokens_estimated`:

| Path | `source_layer` | `tokens_estimated` | Confidence |
|---|---|---|---|
| Accessibility capture, share sheet | `native_app` (spec v1.8 §7, §12.10). A Core older than v1.8 answers 422, and the client resends the event as `chat_plugin` | `true` | Estimated |
| Gateway, OTLP receiver, local models | `infra_agent` | `false` | Measured tokens |
| Safari Web Extension on iOS | `browser_ext` | `true` | Estimated |

Local storage, per install (the `KeyValueStore` port):

| Key | Value |
|---|---|
| `settings` | Core address, enabled app surfaces, local user ID |
| `auth:<Core address>` | `{ key, user_id }` from `POST /v1/installs` |
| `context` | Running characters per conversation, at most 500 |
| `outbox:<Core address>` | Events not yet accepted by that Core, at most 1,000 |
| `last` | Last enriched event or error per app surface |

### 8.1 Core changes wanted later

| Change | Why | Phase |
|---|---|---|
| Link installs: a pairing code that joins several installs (extension, desktop, phone) under one user ID for combined totals, plus a recovery code | People use several devices | 3 |
| A `native_app` source layer (spec v1.8) | Tell desktop and mobile captures apart from chat plugins in reports. **Done** with spec v1.8 | Before 2 |
| Batch ingestion (`POST /v1/events` with an array) | Outbox flushes after long offline periods | 2 |
| Say which client registered (`POST /v1/installs` with `{"client": "desktop"}`) | Operators can tell installs apart in the key list. **Done** in Phase 1: the key's label is "desktop install", "cli install" and so on; no body still means a browser extension | 1 |

## 9. Privacy, permissions and store policy

### 9.1 What leaves the device

The same as the extension (extension design §7): estimated or measured tokens in and out, model, provider, timestamp with UTC offset, install ID. **Never** message text, window titles, file names, conversation IDs, API keys, request or response bodies. Conversation keys used for running totals are hashed and stay in local storage.

### 9.2 Permissions per platform

| Platform | Permission | Asked when | Why |
|---|---|---|---|
| macOS | Accessibility | The user switches on a desktop app | Read the transcript's structure to count characters |
| Android | Accessibility service, limited to the opted-in packages | The user switches on an app, after Stargrain's disclosure screen | Same |
| Android | Notifications | First run | Revoked-key and capture-broken alerts |
| iOS | Safari extension "Allow" for the three chat sites | The user enables the extension | Same as the desktop browsers |
| All desktop | Loopback port for the gateway | The user switches the gateway on | Measured API usage |

### 9.3 Store policy

| Store | Concern | Plan |
|---|---|---|
| Google Play | Accessibility services used for something other than helping users with disabilities need a prominent disclosure, consent and a Play review declaration, and may still be refused | Two Android builds: **store** (share target, browser extensions, widgets, reporting) on Play, and **full** (adds accessibility capture) on GitHub Releases and F-Droid. Apply for Play approval of the full build later, once it has real users and a clean privacy record ([§12](#12-decisions), decision 2) |
| Apple App Store (iOS) | No way to read other apps | iOS measures Safari usage and shared conversations only; the app says so plainly |
| Mac App Store | The sandbox blocks the Accessibility API for other apps | Notarized direct download is the primary macOS channel; a Mac App Store build without AX capture later |
| Microsoft Store | MSIX packaging; UIA is allowed | Store and direct MSI |
| All | "Remote code" | Adapters and parsers are bundled; no downloaded scripts |

## 10. Repository layout, build and release

```
subscriber-client/
  adapters/apps.json          AI-company adapters (data), shared by every client
  conformance/*.json          Test vectors the extension and the core must both pass
  native/                     Rust workspace
    crates/stargrain-core     Shared core (Phase 0, built)
    crates/stargrain-cli      Diagnostic CLI: register, test, record, summary, flush (Phase 0, built)
    crates/stargrain-gateway  Local gateway + OTLP receiver (Phase 1)
    crates/stargrain-ffi      UniFFI bindings for Swift and Kotlin (built: Android uses it)
    apps/desktop              Tauri 2 shell (Phase 1)
    apps/android              Kotlin shell (Phase 3)
    apps/ios                  SwiftUI shell, Safari Web Extension, share extension (Phase 4)
```

### 10.1 CI

A `native` job runs `cargo fmt --check`, `cargo clippy -D warnings` and `cargo test` on Ubuntu. The desktop app is built, linted and tested on `windows-latest`, `macos-latest` and `ubuntu-24.04` by a separate workflow, `desktop.yml`, which runs only when native code changes. It is kept out of `ci.yml` because Core's auto-deploy waits on that workflow's checks. It doesn't upload builds yet. Releases are tagged `native-vX.Y.Z` and signed in the release workflow (Authenticode, Apple notarization, Android signing), with the keys held as repository secrets.

### 10.2 Keeping the extension and the core in step

The extension's logic is TypeScript and the core's is Rust. `subscriber-client/conformance/` holds JSON vectors for each shared rule (model labels, the tracker's decisions, context totals, fingerprints, badge and More detail wording, API usage extraction). The extension's `test/conformance.test.ts`, the SDK's `test/conformance.test.ts` and the core's `tests/conformance.rs` all read the same files, so a rule changed in one place and not the other fails CI.

## 11. Phased plan

| Phase | Delivers | Platforms | Done when |
|---|---|---|---|
| **0. Foundation** (built) | This spec; `stargrain-core`; `stargrain-cli`; `adapters/apps.json`; conformance vectors in three test suites; CI job | Builds on all | CLI registers, sends the Test sample and reads the summary against a local Core |
| **1. Measured on desktop** | Gateway (Anthropic, OpenAI, Gemini, Ollama formats, streaming) and OTLP receiver; Tauri shell with tray badge, panel and settings; "Connect Claude Code" | Windows, macOS; Linux builds produced, untested by users | A Claude Code session and an API script both appear as Measured events, and the panel matches the extension popup for the same events |
| **2. Native desktop apps** | Accessibility adapters for Claude desktop and ChatGPT desktop (macOS AX, Windows UIA), capture status, signature verification routine; Claude Desktop MCP bundle for reporting | Windows, macOS | Three replies produce three events with counts within 5% of the visible text, as in the extension's live checks |
| **3. Android** | UniFFI bindings; Kotlin shell; AccessibilityService for Claude, ChatGPT and Gemini apps (full build); share target; Quick Settings tile and widget; install linking in Core | Android | Same check as Phase 2 on a physical device; store build approved |
| **4. iPhone and iPad** | Safari Web Extension from the extension's code; share extension; widgets; SwiftUI app | iOS, iPadOS | Safari usage on the three sites matches the desktop extension; App Store approved |
| **5. Linux** (provisional) | AT-SPI adapter where vendors ship Linux apps; `.deb` for Ubuntu and Debian, AppImage, Flatpak, apt repository | Ubuntu, Debian | Packages install cleanly on Ubuntu 24.04 and Debian 12; gateway and OTLP receiver verified |

Phases 1 and 3 can run in parallel once Phase 0 is merged: they share only the core.

## 12. Decisions

Decided 2026-11-30. The reasoning, with pros and cons, is in AIforE's decisions memo; the outcome is recorded here.

| # | Question | Decision | What follows |
|---|---|---|---|
| 1 | Source layer for native captures | Use `chat_plugin` for now; add `native_app` in spec v1.8 | **Done:** spec v1.8 (§7, §12.10), the schema and Core accept `native_app`, and the native core sends it, falling back to `chat_plugin` for an older Core |
| 2 | Google Play and the Android accessibility build | Don't apply at launch. The **store** build goes on Play; the **full** build on GitHub Releases and F-Droid. Apply later, with evidence from real users | Two Android build flavors in Phase 3 ([§9.3](#93-store-policy)). On Android 13 and later, the full build's users must allow "restricted settings" before enabling accessibility; the setup screens explain it |
| 3 | Adapter updates between releases | Bundled inside releases only. Signed adapter packs are deferred | A fast patch-release pipeline and a weekly live check of each adapter. Revisit once accessibility capture has shipped. `adapters/apps.json` keeps its `version` field so packs can be added later |
| 4 | Linking installs across devices | A pairing code, plus a downloadable recovery code. Accounts later, optional, mainly for organizations, built with the MCP server's OAuth sign-in. Measuring never requires an account | Core: pairing and recovery endpoints (Phase 3, [§8.1](#81-core-changes-wanted-later)). Installs stay anonymous |
| 5 | Signing accounts | AIforE as an organization on every platform, with at least two admins and two-factor sign-in on each. Keys stay off personal machines: Play App Signing on Android, a cloud signing service on Windows, and CI signing only in a protected release environment | Done: D-U-N-S number, Microsoft Store. Submitted: Chrome Web Store. To do: Apple Developer Program (with the nonprofit fee waiver), Google Play organization account, Windows code signing; check whether Edge Add-ons is covered by the Microsoft account |
| 6 | Crash reporting | None by default. Opt-in reporting may be added later | Nothing to build now |

## 13. Risks and known limits

| Risk | Impact | Mitigation |
|---|---|---|
| Accessibility signatures drift with app redesigns, silently | No measurement until fixed | Capture status from day one; a weekly live check per adapter; `verified` dates |
| Play refuses the accessibility build | No native-app capture on Play | Store build without it; full build outside Play |
| iOS can't see native AI apps | iPhone parity only for Safari and shared conversations | Say so plainly in the app; reporting through connectors; revisit if Apple adds an API |
| Estimated-tier limits carry over (thinking tokens, hidden context, edited messages, 4 chars per token) | Same accuracy as the extension | Measured paths (gateway, OTLP) wherever the user can use them |
| Two implementations of the shared rules | Drift between extension and core | Conformance vectors in CI ([§10.2](#102-keeping-the-extension-and-the-core-in-step)) |
| The gateway is mistaken for interception | Trust | Loopback only, opt-in per app, no certificates, documented |
