//! Conversation-context accounting (mirrors the extension's `src/context.ts`).
//!
//! Chat apps resend the whole conversation as input on every turn, and many render only the
//! last few turns. So the client keeps a running character total per conversation, stored
//! locally, and measures the transcript only for conversations it didn't see from the start.

use serde::{Deserialize, Serialize};

/// Conversations whose running totals are kept (oldest dropped first).
pub const MAX_TRACKED_CONVERSATIONS: usize = 500;

/// Characters in turns a virtualized transcript hasn't rendered, estimated from the
/// placeholders' height and the characters per pixel of the turns it has rendered.
pub fn hidden_chars_estimate(spacer_px: f64, rendered_chars: f64, rendered_px: f64) -> u64 {
    if spacer_px <= 0.0 || rendered_chars <= 0.0 || rendered_px <= 0.0 {
        return 0;
    }
    js_round(spacer_px * (rendered_chars / rendered_px)) as u64
}

/// JavaScript's `Math.round`: halves round toward positive infinity.
pub(crate) fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnResult {
    /// Characters of input the model received for this reply.
    pub input_chars: u64,
    /// Running total to store for the conversation after this reply.
    pub next_context_chars: u64,
}

/// Input for a reply = everything before this turn + the user's new message.
pub fn account_turn(prior_context_chars: u64, user_chars: u64, reply_chars: u64) -> TurnResult {
    let input_chars = prior_context_chars + user_chars;
    TurnResult {
        input_chars,
        next_context_chars: input_chars + reply_chars,
    }
}

/// Running totals per conversation, in insertion order, bounded like the extension's `remember`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ContextTotals(Vec<(String, u64)>);

impl ContextTotals {
    pub fn get(&self, key: &str) -> Option<u64> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| *v)
    }

    /// Set `key` (moving it to the newest position), keeping at most `max` entries.
    pub fn remember(&mut self, key: &str, value: u64, max: usize) {
        self.0.retain(|(k, _)| k != key);
        self.0.push((key.to_owned(), value));
        let excess = self.0.len().saturating_sub(max);
        self.0.drain(..excess);
    }

    pub fn entries(&self) -> &[(String, u64)] {
        &self.0
    }

    pub fn from_entries(entries: Vec<(String, u64)>) -> Self {
        Self(entries)
    }
}

/// Small non-cryptographic hash (FNV-1a over UTF-16 code units, as JavaScript's `charCodeAt`)
/// used to recognize a reply that was re-rendered. Output matches the extension's
/// `fingerprint` exactly: `<UTF-16 length>:<hash in base 36>`. Computed in the capture adapter;
/// it never leaves the device.
pub fn fingerprint(text: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    let mut len = 0usize;
    for unit in text.encode_utf16() {
        h ^= u32::from(unit);
        h = h.wrapping_mul(0x0100_0193);
        len += 1;
    }
    format!("{len}:{}", base36(h))
}

fn base36(mut n: u32) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).expect("ASCII digits")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_context_reproduces_the_live_claude_test() {
        let t1 = account_turn(0, 44, 3792);
        let t2 = account_turn(t1.next_context_chars, 16, 3449);
        let t3 = account_turn(t2.next_context_chars, 16, 3487);
        assert_eq!(
            [t1.input_chars, t2.input_chars, t3.input_chars],
            [44, 3852, 7317]
        );
        assert_eq!(t3.next_context_chars, 10_804);
    }

    #[test]
    fn totals_are_bounded_and_refreshed() {
        let mut t = ContextTotals::default();
        t.remember("a", 1, 2);
        t.remember("b", 2, 2);
        t.remember("a", 3, 2); // moves to newest
        t.remember("c", 4, 2); // drops b, the oldest
        assert_eq!(t.entries(), &[("a".to_string(), 3), ("c".to_string(), 4)]);
    }
}
