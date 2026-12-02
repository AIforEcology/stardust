//! Conversations the user shares to Stargrain on purpose (Android share target, iOS share
//! extension; native-clients.md §4, §7). Only character counts leave this module: the text itself
//! is never stored or sent.
//!
//! Shared text comes in three shapes:
//! - a copied conversation with role lines ("You said:", "ChatGPT said:", "User:", "Assistant:"),
//!   which is split into the user's characters (input) and the AI's (output);
//! - a single copied reply with no role lines, counted as output;
//! - a bare link (what the apps' own Share buttons send), which has no text to count and is
//!   refused with a message saying what to share instead.

use crate::adapters::{app_by_id, app_for_native_id, Surface};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedConversation {
    /// The AI app it came from, when the sending package or the text says so.
    pub app_id: Option<&'static str>,
    pub input_chars: u64,
    pub output_chars: u64,
    /// Role lines found (0 when the text is one reply).
    pub turns: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareError {
    Empty,
    /// Only a link: the app's Share button sends one, but there is nothing to count.
    LinkOnly,
}

impl ShareError {
    pub fn message(&self) -> &'static str {
        match self {
            ShareError::Empty => "Nothing to measure: the shared text is empty.",
            ShareError::LinkOnly => "That's a link, so there's nothing to count. Copy the conversation's text in the app (or a reply), then share or paste the text to Stargrain.",
        }
    }
}

const USER: &[&str] = &[
    "you said:",
    "you:",
    "user:",
    "human:",
    "me:",
    "prompt:",
    "question:",
];

/// (marker, app id it implies)
const AI: &[(&str, Option<&str>)] = &[
    ("chatgpt said:", Some("chatgpt")),
    ("claude said:", Some("claude")),
    ("gemini said:", Some("gemini")),
    ("copilot said:", Some("copilot")),
    ("chatgpt:", Some("chatgpt")),
    ("claude:", Some("claude")),
    ("gemini:", Some("gemini")),
    ("copilot:", Some("copilot")),
    ("perplexity:", Some("perplexity")),
    ("le chat:", Some("le-chat")),
    ("assistant:", None),
    ("ai:", None),
    ("answer:", None),
];

enum Role {
    User,
    Ai(Option<&'static str>),
}

/// The role a line starts, and the rest of the line after the marker.
fn role_line(line: &str) -> Option<(Role, &str)> {
    let t = line.trim_start();
    let lower = t.to_lowercase();
    for m in USER {
        if lower.starts_with(m) {
            return Some((Role::User, &t[m.len()..]));
        }
    }
    for (m, app) in AI {
        if lower.starts_with(m) {
            let app = app.and_then(|id| app_by_id(id).map(|a| a.id.as_str()));
            return Some((Role::Ai(app), &t[m.len()..]));
        }
    }
    None
}

fn chars(s: &str) -> u64 {
    s.trim().chars().count() as u64
}

fn is_link_only(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    !words.is_empty()
        && words
            .iter()
            .any(|w| w.starts_with("https://") || w.starts_with("http://"))
        && words.len() <= 6
}

/// The app a link points at (`https://claude.ai/share/...` → claude).
fn app_from_link(text: &str) -> Option<&'static str> {
    text.split_whitespace().find_map(|w| {
        let host = w.split("://").nth(1)?.split('/').next()?;
        crate::adapters::app_for_host(host).map(|a| a.id.as_str())
    })
}

/// Split shared text into input and output characters. `source_package` is the sending Android
/// package (or iOS bundle ID) when the system says which app shared it.
pub fn parse_shared(
    text: &str,
    source_package: Option<&str>,
) -> Result<SharedConversation, ShareError> {
    let from_source = source_package.and_then(|p| {
        app_for_native_id(Surface::Android, p)
            .or_else(|| app_for_native_id(Surface::Ios, p))
            .map(|a| a.id.as_str())
    });
    if text.trim().is_empty() {
        return Err(ShareError::Empty);
    }
    if is_link_only(text) {
        return Err(ShareError::LinkOnly);
    }

    let mut input = 0u64;
    let mut output = 0u64;
    let mut turns = 0u32;
    let mut from_text: Option<&'static str> = None;
    // Text before the first role line, and text with no role lines at all, is a reply.
    let mut current_is_user = false;
    let mut buf = String::new();
    let flush = |buf: &mut String, is_user: bool, input: &mut u64, output: &mut u64| {
        let n = chars(buf);
        if is_user {
            *input += n;
        } else {
            *output += n;
        }
        buf.clear();
    };
    for line in text.lines() {
        match role_line(line) {
            Some((role, rest)) => {
                flush(&mut buf, current_is_user, &mut input, &mut output);
                turns += 1;
                current_is_user = matches!(role, Role::User);
                if let Role::Ai(Some(app)) = role {
                    from_text.get_or_insert(app);
                }
                buf.push_str(rest);
                buf.push('\n');
            }
            None => {
                buf.push_str(line);
                buf.push('\n');
            }
        }
    }
    flush(&mut buf, current_is_user, &mut input, &mut output);

    Ok(SharedConversation {
        app_id: from_source.or(from_text).or_else(|| app_from_link(text)),
        input_chars: input,
        output_chars: output,
        turns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_conversation_is_split_by_role() {
        let text = "You said:\nWhat is 2+2?\nChatGPT said:\nIt's 4.\nYou said:\nThanks";
        let s = parse_shared(text, None).unwrap();
        assert_eq!(
            s.input_chars,
            "What is 2+2?".len() as u64 + "Thanks".len() as u64
        );
        assert_eq!(s.output_chars, "It's 4.".len() as u64);
        assert_eq!(s.turns, 3);
        assert_eq!(s.app_id, Some("chatgpt"));
    }

    #[test]
    fn markers_on_the_same_line_and_any_case() {
        let s = parse_shared("USER: hi there\nAssistant: hello", None).unwrap();
        assert_eq!((s.input_chars, s.output_chars), (8, 5));
        assert_eq!(s.app_id, None);
    }

    #[test]
    fn a_single_reply_is_output() {
        let s = parse_shared("Here is a poem about rivers.", None).unwrap();
        assert_eq!((s.input_chars, s.output_chars, s.turns), (0, 28, 0));
    }

    #[test]
    fn characters_not_bytes() {
        let s = parse_shared("Claude: héllo wörld", None).unwrap();
        assert_eq!(s.output_chars, 11);
        assert_eq!(s.app_id, Some("claude"));
    }

    #[test]
    fn links_and_empty_text_are_refused() {
        assert_eq!(
            parse_shared("https://claude.ai/share/abc123", None),
            Err(ShareError::LinkOnly)
        );
        assert_eq!(
            parse_shared("Check this out https://chatgpt.com/share/x", None),
            Err(ShareError::LinkOnly)
        );
        assert_eq!(parse_shared("   \n", None), Err(ShareError::Empty));
    }

    #[test]
    fn unknown_source_package_falls_back_to_the_text() {
        let s = parse_shared("Gemini said: ok", Some("com.example.notes")).unwrap();
        assert_eq!(s.app_id, Some("gemini"));
    }
}
