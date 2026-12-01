# Stargrain desktop

A tray app for Windows and macOS, with Linux provisional, built on the shared core ([`../../crates/stargrain-core`](../../crates/stargrain-core/)). Design: [`docs/architecture/native-clients.md`](../../../../docs/architecture/native-clients.md) §6.

**Phase 1 (this version):**

- **Tray icon:** the Stargrain sparkle in the grade's color, like the extension's toolbar badge, grey until the first result. The code shows in the tooltip, and next to the icon on macOS and Linux. Click it, or choose **Open Stargrain**, for the panel.
- **On macOS, a Dock icon** as well, so Stargrain is in Cmd-Tab like other apps. Clicking it reopens the panel.
- **The panel**, in the extension popup's style and wording: last result, your total (each with **More detail**), the Test button, the Core address, and anything waiting to be sent.
- **The local gateway**, switched on from the panel (off by default). Apps you point at it are measured exactly from their API responses. Claude Code, Codex CLI and Gemini CLI can send their telemetry instead. The panel shows the settings to copy for each.

Measuring native AI apps such as Claude's and ChatGPT's desktop apps comes in Phase 2.

Closing the panel hides it, and the app keeps running in the tray (and the Dock, on macOS). Quit from the tray menu, with Cmd-Q, or from the Dock. State is shared with the `stargrain` CLI: `%APPDATA%\Stargrain`, `~/Library/Application Support/Stargrain` or `~/.config/stargrain`, or `$STARGRAIN_HOME`. Don't run `stargrain gateway` while the app's gateway is on, since both use port 4319.

## Build

Needs Rust 1.80+. On Linux, also the webview and tray libraries:

```bash
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev   # Ubuntu 22.04+, Debian 12+
cargo run                                    # development build
STARGRAIN_SHOW_PANEL=1 cargo run             # open the panel at start
STARDUST_API_BASE=https://core.aifore.org cargo build --release   # hosted Core as the default
```

This is its own Cargo workspace, so the core's CI job doesn't need the webview libraries. [`desktop.yml`](../../../../.github/workflows/desktop.yml) checks it on Windows, macOS and Linux. Signed installers (MSIX/MSI, notarized DMG, `.deb` and AppImage) come with the release workflow, which needs the signing accounts in the spec's open decision 5. The `tauri` CLI can bundle unsigned installers locally (`cargo install tauri-cli`, then `cargo tauri build`); macOS bundles also need an `icons/icon.icns`.

Checked on Linux (Xvfb, 2026-11-30) against a local Core:

- The panel shows the Test result (`B2-S`) and the updated total.
- Switching the gateway on started it, and a Claude Code telemetry record appeared live as `C3-M`.
- After a restart, the gateway came back on and the last result was restored.

The tray itself wasn't checked: the container has no desktop session for a tray. Windows and macOS are checked by CI builds only so far.
