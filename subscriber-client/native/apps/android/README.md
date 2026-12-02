# Stargrain for Android

Phase 3 of [`native-clients.md`](../../../../docs/architecture/native-clients.md) §11, store build. Kotlin and Jetpack Compose over the shared Rust core (`crates/stargrain-ffi`, through UniFFI).

**This version:**

- **Main screen:** the desktop panel's content and wording: last result (with **More detail**), your total, the Test button and the Core address.
- **Share target:** share a copied reply or conversation from any app to **Measure with Stargrain**. Stargrain shows the characters it will count (yours and the AI's, split on lines like "You said:" and "ChatGPT said:") and which AI app it came from. It records an Estimated event only when you tap **Record**. The text is never stored or sent. A bare link (what the AI apps' Share buttons send) is refused with a note saying to share the text.
- **Quick Settings tile:** the latest result's badge (for example `B2`); tap to open the app.

Measuring other AI apps' screens through Android accessibility (the **full** build, off Google Play) comes next.

## Build

Needs JDK 17+, the Android SDK (platform 37.2, NDK r28), Rust with the `aarch64-linux-android` and `x86_64-linux-android` targets, and `cargo-ndk` (`cargo install cargo-ndk`).

```bash
./gradlew assembleDebug
```

Gradle runs `build-rust.sh` first, which builds the core for arm64-v8a and x86_64 and generates the Kotlin bindings into `app/build/`. Builds talk to the hosted Core (`https://core.aifore.org`) unless `STARDUST_API_BASE` is set; a Core on the emulator's host is `http://10.0.2.2:8080`.

Checked on the Android 16 emulator (arm64, 2026-12-01) against the hosted Core: Test gave `B2-S`; sharing a copied ChatGPT conversation counted 42 and 81 characters, detected ChatGPT and recorded `CX-XS` (model not shown in shared text); the tile showed `B2`.
