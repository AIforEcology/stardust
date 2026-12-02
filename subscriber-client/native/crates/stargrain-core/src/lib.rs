//! Shared core of the Stargrain native clients (docs/architecture/native-clients.md).
//!
//! Everything here is platform-neutral. The core reaches the network, disk and clock only
//! through the ports in [`client::HttpTransport`], [`store::KeyValueStore`] and [`meter::Clock`],
//! so each platform shell (Tauri desktop, Android, iOS) and the CLI supply their own.
//!
//! The pure rules mirror the browser extension's TypeScript modules one to one, and both are
//! checked against the shared vectors in `subscriber-client/conformance/`:
//!
//! | Rust module | Extension module |
//! |---|---|
//! | [`tracker`] | `src/tracker.ts` |
//! | [`context`] | `src/context.ts` |
//! | [`estimate`] | `src/estimate.ts` |
//! | [`format`] | `src/format.ts` |
//! | [`adapters`] | `src/sites.ts` (parsers) |
//! | [`client`] | `src/settings.ts` (`coreFetch`) |
//! | [`extract`] | `sdk-js/src/extract.ts` |
//!
//! Privacy rule (spec §14.1): no type in this crate has a field for message text.

pub mod adapters;
pub mod client;
pub mod context;
pub mod estimate;
pub mod extract;
pub mod format;
pub mod meter;
pub mod outbox;
pub mod settings;
pub mod share;
pub mod store;
pub mod tracker;
pub mod types;

pub use meter::{Meter, Observation, ObservedTurn};
