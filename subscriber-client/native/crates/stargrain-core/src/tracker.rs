//! Decides which replies in a chat transcript are new usage, as opposed to history
//! (mirrors the extension's `src/tracker.ts`; pure logic, no UI access).
//!
//! Timing alone can't tell them apart: apps load history late (opening a chat, scrolling up,
//! switching chats). So a reply counts only if something shows it was produced while we watched:
//!
//! - it follows a user turn that appeared at the bottom of the transcript with no reply after it
//!   (the user sent it while we watched), or
//! - it was seen in progress: its text grew between observations, it was empty, or the app
//!   flagged it as streaming.
//!
//! History fails both: it arrives complete, together with the question it answered.
//!
//! The extension identifies turns by DOM element (weak references). Native capture adapters
//! identify them by a stable element ID (an accessibility runtime ID or node ID), so state is
//! kept by ID and bounded to [`MAX_TRACKED_TURNS`], oldest dropped first.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;

use serde::{Deserialize, Serialize};

/// Turns whose state is remembered per tracker (oldest forgotten first).
pub const MAX_TRACKED_TURNS: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TurnKind {
    User,
    Reply,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn<K> {
    pub id: K,
    pub kind: TurnKind,
    pub chars: u64,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedReply<K> {
    pub reply: Turn<K>,
    /// The user turn the reply answers, if one precedes it.
    pub user: Option<Turn<K>>,
}

#[derive(Debug, Clone)]
struct ReplyState {
    last_chars: u64,
    stable: u32,
    live: bool,
    done: bool,
}

#[derive(Debug, Clone)]
pub struct ReplyTracker<K: Eq + Hash + Clone> {
    stable_polls: u32,
    seen_users: HashSet<K>,
    pending_users: HashSet<K>,
    replies: HashMap<K, ReplyState>,
    order: VecDeque<K>,
    started: bool,
}

impl<K: Eq + Hash + Clone> Default for ReplyTracker<K> {
    fn default() -> Self {
        Self::new(2)
    }
}

impl<K: Eq + Hash + Clone> ReplyTracker<K> {
    /// A reply counts as finished once its length is unchanged for `stable_polls` observations.
    pub fn new(stable_polls: u32) -> Self {
        Self {
            stable_polls,
            seen_users: HashSet::new(),
            pending_users: HashSet::new(),
            replies: HashMap::new(),
            order: VecDeque::new(),
            started: false,
        }
    }

    fn remember(&mut self, id: &K) {
        self.order.push_back(id.clone());
        while self.order.len() > MAX_TRACKED_TURNS {
            if let Some(old) = self.order.pop_front() {
                self.seen_users.remove(&old);
                self.pending_users.remove(&old);
                self.replies.remove(&old);
            }
        }
    }

    /// Observe the transcript (turns in display order). Returns replies that just finished and are new.
    pub fn observe(&mut self, turns: &[Turn<K>]) -> Vec<FinishedReply<K>> {
        if !self.started {
            // Everything on screen at start is history.
            for t in turns {
                match t.kind {
                    TurnKind::User => {
                        if self.seen_users.insert(t.id.clone()) {
                            self.remember(&t.id);
                        }
                    }
                    TurnKind::Reply => {
                        let state = ReplyState {
                            last_chars: t.chars,
                            stable: 0,
                            live: false,
                            done: true,
                        };
                        if self.replies.insert(t.id.clone(), state).is_none() {
                            self.remember(&t.id);
                        }
                    }
                }
            }
            self.started = true;
            return Vec::new();
        }

        let mut finished = Vec::new();
        let mut last_user: Option<&Turn<K>> = None;
        for (i, t) in turns.iter().enumerate() {
            if t.kind == TurnKind::User {
                if !self.seen_users.contains(&t.id) {
                    self.seen_users.insert(t.id.clone());
                    self.remember(&t.id);
                    // Sent just now: it sits at the bottom, nothing answers it yet.
                    if !turns[i + 1..].iter().any(|x| x.kind == TurnKind::Reply) {
                        self.pending_users.insert(t.id.clone());
                    }
                }
                last_user = Some(t);
                continue;
            }

            match self.replies.get_mut(&t.id) {
                None => {
                    let answers_pending =
                        last_user.is_some_and(|u| self.pending_users.remove(&u.id));
                    let state = ReplyState {
                        last_chars: t.chars,
                        stable: 0,
                        live: answers_pending || t.streaming || t.chars == 0,
                        done: false,
                    };
                    self.replies.insert(t.id.clone(), state);
                    self.remember(&t.id);
                }
                Some(state) => {
                    if state.done {
                        continue;
                    }
                    if t.chars != state.last_chars || t.streaming {
                        state.live = true;
                        state.stable = 0;
                        state.last_chars = t.chars;
                        continue;
                    }
                    state.stable += 1;
                    if state.stable < self.stable_polls || t.chars == 0 {
                        continue;
                    }
                    state.done = true;
                    if state.live {
                        finished.push(FinishedReply {
                            reply: t.clone(),
                            user: last_user.cloned(),
                        });
                    }
                }
            }
        }
        finished
    }
}
