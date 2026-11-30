//! Events waiting to be accepted by Core (native-clients.md §7.3, RFC 0001 §3.2).
//!
//! Every event is written here before it is sent and removed only once Core accepts it, so an
//! event captured offline is sent later with its original timestamp (time of use, not time of
//! export). Each event has a client-assigned `event_id`, and Core stores an ID once, so resending
//! after a lost answer can't double count.
//!
//! Each Core address has its own outbox, like its own key: switching Cores never sends events
//! captured for one Core to another.

use crate::settings;
use crate::store::{get_as, set_as, KeyValueStore, StoreError};
use crate::types::UsageEvent;

/// Events kept while Core is unreachable (oldest dropped first).
pub const MAX_OUTBOX: usize = 1000;
pub struct Outbox<'a> {
    store: &'a dyn KeyValueStore,
    key: String,
    dropped_key: String,
}

impl<'a> Outbox<'a> {
    /// The outbox for the current Core address.
    pub fn new(store: &'a dyn KeyValueStore) -> Self {
        let base = settings::load(store)
            .map(|s| s.api_base)
            .unwrap_or_default();
        Self {
            store,
            key: format!("outbox:{base}"),
            dropped_key: format!("outbox_dropped:{base}"),
        }
    }

    pub fn pending(&self) -> Vec<UsageEvent> {
        get_as(self.store, &self.key).unwrap_or_default()
    }

    /// Events dropped because the outbox was full.
    pub fn dropped(&self) -> u64 {
        get_as(self.store, &self.dropped_key).unwrap_or(0)
    }

    /// Replace the pending events (tests and repairs).
    pub fn replace(&self, events: &[UsageEvent]) -> Result<(), StoreError> {
        set_as(self.store, &self.key, &events)
    }

    /// Add an event, giving it an `event_id` if it has none. Returns the ID.
    pub fn push(&self, mut event: UsageEvent) -> Result<String, StoreError> {
        let id = event
            .event_id
            .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone();
        let mut all = self.pending();
        all.push(event);
        let excess = all.len().saturating_sub(MAX_OUTBOX);
        if excess > 0 {
            all.drain(..excess);
            set_as(
                self.store,
                &self.dropped_key,
                &(self.dropped() + excess as u64),
            )?;
        }
        set_as(self.store, &self.key, &all)?;
        Ok(id)
    }

    pub fn remove(&self, event_id: &str) -> Result<(), StoreError> {
        let mut all = self.pending();
        all.retain(|e| e.event_id.as_deref() != Some(event_id));
        set_as(self.store, &self.key, &all)
    }
}
