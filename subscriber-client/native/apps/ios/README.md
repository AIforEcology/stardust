# Stargrain for iPhone and iPad

Phase 4 of [`native-clients.md`](../../../../docs/architecture/native-clients.md) §11. SwiftUI over the shared Rust core (`crates/stargrain-ffi`, through UniFFI, as an XCFramework), the same core as the desktop and Android apps.

**This version:**

- **Main screen:** the desktop panel's content and wording: last result (with **More detail**), your total, the Test button and the Core address.
- **Share extension, "Measure with Stargrain":** share a copied reply or conversation from any app. It shows the characters it will count (yours and the AI's) and which AI app it came from, and records an Estimated event only when you tap **Record**. The text is never stored or sent. The app and the extension share one state file through the app group `group.org.aifore.stargrain`, so they are one install.

Still to come in Phase 4: the Safari Web Extension (from the browser extension's code) and widgets.

## Build

Needs Xcode 16+, Rust with the `aarch64-apple-ios` and `aarch64-apple-ios-sim` targets, and [XcodeGen](https://github.com/yonaskolb/XcodeGen).

```bash
./build-rust.sh          # the core as build/StargrainCoreFFI.xcframework, and its Swift bindings
xcodegen                 # Stargrain.xcodeproj from project.yml (not committed)
xcodebuild -project Stargrain.xcodeproj -scheme Stargrain -sdk iphonesimulator build
```

Builds talk to the hosted Core (`https://core.aifore.org`) unless `STARDUST_API_BASE` is set when running `build-rust.sh`. Running on a device needs a development team (Apple Developer Program, open decision 5 in the spec).

Checked on the iOS 27.2 simulator (iPhone 18 Pro, 2026-12-01) against the hosted Core: Test gave `B2-S`; in Safari, selecting a copied ChatGPT conversation and sharing it to Stargrain counted 42 and 81 characters, detected ChatGPT and recorded `CX-XS`; the open app then showed that result and the total (with the `FileStore` fix for two processes on one state file).
