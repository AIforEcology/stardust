# Native apps: architecture of each Stargrain app

One diagram per native Stargrain app, showing what runs inside it and how it reaches Stargrain Core. The shared design (one Rust core, ports and adapters, capture paths, privacy rules) is in [`native-clients.md`](native-clients.md); this page zooms in on each app as it is built today.

**Status:** 2026-12-01. Solid boxes are built; **dashed boxes are planned**.

| App | Code | State |
|---|---|---|
| [Desktop (Windows, macOS, Linux provisional)](#1-desktop-windows-and-macos) | `subscriber-client/native/apps/desktop` | Phase 1 built: tray, panel, local gateway, coding tools connected automatically. Accessibility capture of native AI apps is Phase 2 |
| [CLI and local gateway](#2-cli-and-local-gateway) | `crates/stargrain-cli`, `crates/stargrain-gateway` | Built |
| [Android](#3-android) | `subscriber-client/native/apps/android` ([PR #95](https://github.com/AIforEcology/stardust/pull/95), not yet on `main`) | Store build: main screen, share target, Quick Settings tile. Accessibility capture (full build) is next |
| [iPhone and iPad](#4-iphone-and-ipad) | `subscriber-client/native/apps/ios` (not started) | Planned (Phase 4) |

Every app follows the same rules: measuring is opt-in, only counts and model names leave the device (never text, keys or request bodies), events wait in an offline outbox, and the numbers and wording come from `stargrain-core`, so each app shows the same results as the browser extension.

## Shared pieces

```mermaid
flowchart TB
  classDef planned stroke-dasharray: 5 5,color:#666
  subgraph Crates["subscriber-client/native/crates"]
    CORE["stargrain-core<br/>tracker · context · estimate · extract<br/>meter · consent/settings · outbox<br/>Core client · format (display rules)"]
    PLAT["stargrain-platform<br/>UreqTransport (HTTP) · LocalClock · state folder"]
    GWC["stargrain-gateway<br/>API proxy · OTLP receiver · connect"]
    FFI["stargrain-ffi<br/>UniFFI: Kotlin and Swift"]
    CLI["stargrain-cli"]
  end
  ADP["adapters/apps.json<br/>Claude · ChatGPT · Gemini"] --> CORE
  CONF["conformance/*.json<br/>shared test vectors"] -.-> CORE
  PLAT --> CORE
  GWC --> CORE
  FFI --> CORE
  FFI --> PLAT
  CLI --> CORE
  CLI --> GWC
  DESK["Desktop app (Tauri 2)"] --> CORE
  DESK --> GWC
  DESK --> PLAT
  ANDR["Android app (Kotlin)"] --> FFI
  IOS["iOS app (Swift)"]:::planned -.-> FFI
```

## 1. Desktop (Windows and macOS)

A Tauri 2 tray app (Linux builds are provisional). The **core thread** is the only owner of the `Meter`, the state file and the Core connection; the panel, the tray and the gateway talk to it by message (`core_thread::Msg`), so state is written from one place. The gateway is on by default, release builds start at login, and installed coding tools are connected automatically, each with its own off switch.

```mermaid
flowchart LR
  classDef planned stroke-dasharray: 5 5,color:#666
  classDef ext fill:#f4f4f4,stroke:#999

  subgraph Mac["This computer"]
    direction LR
    subgraph Tools["AI coding tools"]
      CC["Claude Code"]:::ext
      CX["Codex CLI"]:::ext
      GC["Gemini CLI"]:::ext
    end
    APPS["Your own apps and scripts<br/>(base URL set by you)"]:::ext
    NAT["Claude, ChatGPT and Gemini<br/>desktop apps"]:::ext
    CFG["Tool settings files<br/>~/.claude/settings.json<br/>~/.codex/config.toml<br/>~/.gemini/settings.json"]:::ext

    subgraph App["Stargrain desktop (Tauri 2)"]
      direction TB
      UI["Panel (WebView)<br/>ui/index.html · panel.js · panel.css<br/>last result · your total · More detail<br/>Test · Core address · tool switches"]
      TRAY["Tray icon + macOS Dock icon<br/>grade-colored sparkle, code in tooltip<br/>(tray.rs)"]
      MAIN["main.rs<br/>Tauri commands · start at login<br/>auto-connect tools"]
      subgraph GW["Local gateway · 127.0.0.1:4319"]
        PROXY["API proxy<br/>/anthropic · /openai · /gemini · /ollama"]
        OTLP["OTLP receiver<br/>/v1/logs (JSON or protobuf)"]
      end
      CONN["connect<br/>writes and removes only<br/>Stargrain's own settings"]
      CT["Core thread (core_thread.rs)<br/>Meter · Outbox"]
      AX["Accessibility capture<br/>Windows UIA · macOS AX<br/>(Phase 2)"]:::planned
      ST[("State folder<br/>%APPDATA%\Stargrain<br/>~/Library/Application Support/Stargrain<br/>~/.config/stargrain")]
    end
  end

  APIS["AI company APIs<br/>Anthropic · OpenAI · Google · Ollama"]:::ext
  SC["Stargrain Core<br/>core.aifore.org or self-hosted"]

  UI <-- "invoke / events" --> MAIN
  TRAY --> MAIN
  MAIN -- "Msg" --> CT
  MAIN --> CONN --> CFG
  CC & CX & GC -- "OpenTelemetry logs" --> OTLP
  APPS -- "API requests" --> PROXY
  PROXY -- "same request, unchanged" --> APIS
  PROXY -- "usage (measured tokens)" --> CT
  OTLP -- "usage (measured tokens)" --> CT
  NAT -.-> AX -.-> CT
  CT <--> ST
  CT -- "HTTPS: installs · events · summary" --> SC
  CT -- "badge" --> TRAY
```

| Part | Where | Notes |
|---|---|---|
| Panel | `apps/desktop/ui/` | The extension popup's layout and wording; every number and label comes from `stargrain_core::format` |
| Tray and Dock | `apps/desktop/src/tray.rs` | Grey until the first result; the code shows next to the icon on macOS and Linux |
| Core thread | `apps/desktop/src/core_thread.rs` | `Meter`, `Outbox`, `FileStore`, `UreqTransport`; shares its state folder with the CLI |
| Gateway | `crates/stargrain-gateway` | Forwards API calls unchanged and reads `usage`; never stores keys or bodies; loopback only, OTLP needs a per-install token |
| Connect | `crates/stargrain-gateway/src/connect.rs` | Leaves alone a tool that already sends telemetry elsewhere, and any settings file it can't parse |
| Accessibility capture | Phase 2 | Per app and surface, off until switched on ([`native-clients.md` §4.1](native-clients.md#41-accessibility-capture)) |

## 2. CLI and local gateway

`stargrain` is a diagnostic CLI on the same core and gateway as the desktop app, and it shares the desktop app's state folder and OTLP token. Don't run `stargrain gateway` while the desktop app's gateway is on: both use port 4319.

```mermaid
flowchart LR
  classDef ext fill:#f4f4f4,stroke:#999

  USER(["Terminal"]):::ext
  subgraph CLI["stargrain (crates/stargrain-cli)"]
    direction TB
    CMDS["Commands<br/>status · core &lt;url&gt; · test · summary<br/>record &lt;provider&gt; &lt;model&gt; &lt;in&gt; &lt;out&gt;<br/>connect · disconnect · gateway · flush<br/>--json for scripts"]
    METER["stargrain-core Meter<br/>+ Outbox"]
    subgraph GWS["stargrain gateway (foreground)"]
      PROXY["API proxy<br/>127.0.0.1:4319/&lt;provider&gt;"]
      OTLP["OTLP receiver /v1/logs"]
    end
    PLAT["stargrain-platform<br/>UreqTransport · LocalClock"]
  end
  ST[("Shared state folder<br/>(same as the desktop app)")]
  TOOLS["Claude Code · Codex CLI · Gemini CLI"]:::ext
  APPS["Apps pointed at the gateway"]:::ext
  APIS["AI company APIs"]:::ext
  SC["Stargrain Core"]

  USER --> CMDS --> METER
  CMDS -- "gateway" --> GWS
  CMDS -- "connect / disconnect" --> CFG["Tool settings files"]:::ext
  TOOLS -- "OpenTelemetry" --> OTLP --> METER
  APPS --> PROXY --> APIS
  PROXY -- "usage" --> METER
  METER <--> ST
  METER --> PLAT -- "HTTPS" --> SC
```

## 3. Android

Kotlin and Jetpack Compose over the Rust core through UniFFI (`stargrain-ffi`). One `Stargrain` object per process owns the `Meter` on its own thread; results come back as JSON in the same shape the desktop panel uses. The store build needs only the `INTERNET` permission.

```mermaid
flowchart LR
  classDef planned stroke-dasharray: 5 5,color:#666
  classDef ext fill:#f4f4f4,stroke:#999

  subgraph Phone["Android phone"]
    direction LR
    AIAPP["ChatGPT · Claude · Gemini apps"]:::ext
    QS["Quick Settings panel"]:::ext
    subgraph App["Stargrain for Android"]
      direction TB
      MAIN["MainActivity (Compose)<br/>last result · your total · More detail<br/>Test · Core address"]
      SHARE["ShareActivity<br/>share target 'Measure with Stargrain'<br/>shows counts, records only on Record"]
      TILE["StargrainTileService<br/>latest code, e.g. B2"]
      APPC["StargrainApp<br/>one core per process"]
      WIDGET["Home-screen widget"]:::planned
      ACC["AccessibilityService<br/>opted-in packages only<br/>(full build, off Google Play)"]:::planned
      subgraph Rust["Rust core via UniFFI (stargrain-ffi)"]
        FFI["Stargrain<br/>panel · badge · summary · send_test<br/>inspect_shared · record_shared · flush"]
        METER["stargrain-core Meter + Outbox<br/>(own thread)"]
        PLAT["UreqTransport · LocalClock"]
      end
      ST[("App private files<br/>FileStore")]
    end
  end
  SC["Stargrain Core"]

  AIAPP -- "Share: copied reply or conversation (text)" --> SHARE
  SHARE -- "text → counts in Rust;<br/>text is never stored or sent" --> FFI
  MAIN --> APPC
  SHARE --> APPC
  TILE --> APPC
  APPC --> FFI --> METER
  QS --- TILE
  METER <--> ST
  METER --> PLAT -- "HTTPS" --> SC
  AIAPP -.-> ACC -.-> FFI
  WIDGET -.-> FFI
```

| Part | File | Notes |
|---|---|---|
| Main screen | `MainActivity.kt`, `Ui.kt` | The desktop panel's content and wording, rendered in Compose |
| Share target | `ShareActivity.kt` | Splits on lines like "You said:" and "ChatGPT said:", detects the sending app, refuses a bare link. Records an Estimated event only on **Record** |
| Quick Settings tile | `StargrainTileService.kt` | Code in the label, tap opens the app |
| Core | `StargrainApp.kt` → `stargrain-ffi` | `Stargrain(filesDir, "android")`: registers as an "android install" |
| Accessibility capture | Full build, planned | Store and full builds per [`native-clients.md` §9.3](native-clients.md#93-store-policy) |

## 4. iPhone and iPad

**Planned (Phase 4); nothing is built yet.** iOS doesn't let one app read another, so Stargrain measures Safari usage on the three chat sites and conversations the user shares on purpose ([`native-clients.md` §4](native-clients.md#4-capture-paths-by-platform), [§9.3](native-clients.md#93-store-policy)).

```mermaid
flowchart LR
  classDef planned stroke-dasharray: 5 5,color:#666
  classDef ext fill:#f4f4f4,stroke:#999

  subgraph Phone["iPhone or iPad (planned)"]
    direction LR
    SAFARI["Safari: chatgpt.com · claude.ai<br/>gemini.google.com"]:::ext
    AIAPP["ChatGPT · Claude · Gemini apps"]:::ext
    subgraph App["Stargrain for iOS"]
      direction TB
      SWE["Safari Web Extension<br/>built from the browser extension's code"]:::planned
      SHX["Share extension<br/>'Measure with Stargrain'"]:::planned
      MAIN["SwiftUI app<br/>main screen, same wording"]:::planned
      WID["Home-screen and Lock Screen widgets<br/>latest code"]:::planned
      subgraph Rust["Rust core via UniFFI (XCFramework)"]
        FFI["Stargrain (stargrain-ffi)"]:::planned
        METER["stargrain-core Meter + Outbox"]:::planned
      end
      GRP[("App group storage<br/>shared by app and extensions")]:::planned
    end
  end
  SC["Stargrain Core"]

  SAFARI -.-> SWE -.-> FFI
  AIAPP -. "Share" .-> SHX -.-> FFI
  MAIN -.-> FFI
  WID -.-> GRP
  FFI -.-> METER
  METER -.-> GRP
  METER -. "HTTPS" .-> SC
```

Safari events are sent as `browser_ext` and shared conversations as `native_app`, both Estimated ([`native-clients.md` §8](native-clients.md#8-data-model-and-core-api)).
