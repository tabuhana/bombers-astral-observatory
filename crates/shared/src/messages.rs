use std::fmt;

use serde::{Deserialize, Serialize};

/// The longest message, in characters.
pub const LONGEST_MESSAGE: usize = 4000;
pub const MOST_PINS: usize = 50;
/// On one message: different ones, and all together.
pub const MOST_EMOJI: usize = 20;
pub const MOST_REACTIONS: usize = 50;
/// How many come at once.
pub const PAGE: usize = 50;
const SHORT: usize = 120;

/// One message, as either of the two sees it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// When Astral took it, in thousandths of a second. No two in a chat have the same,
    /// so it's also what the message is called.
    pub at: u64,
    /// The id of whoever wrote it.
    pub by: String,
    /// What the writer's own `cup` called it while it wasn't sent yet.
    pub mark: String,
    /// Higher at every change in this chat. Of two of the same message, the higher counts.
    pub changed: u64,
    /// None when it was deleted.
    pub words: Option<String>,
    pub edited: bool,
    pub pinned: bool,
    pub reply: Option<Reply>,
    pub reactions: Vec<Reaction>,
}

/// What a message answers.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub at: u64,
    pub by: String,
    /// The beginning of it. None when it was deleted.
    pub words: Option<String>,
}

impl Reply {
    pub fn to(at: u64, by: &str, words: Option<&str>) -> Self {
        let by = by.to_string();
        let words = words.map(|words| words.chars().take(SHORT).collect());
        Self { at, by, words }
    }
}

impl Message {
    /// How an answer to it shows it.
    pub fn as_reply(&self) -> Reply {
        Reply::to(self.at, &self.by, self.words.as_deref())
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Reaction {
    pub emoji: String,
    pub by: Vec<String>,
}

/// One friend's chat, as a list of chats shows it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    pub friend: String,
    /// Messages of theirs since the last one you read.
    pub new: u32,
    /// How far you have read, and how far they have. None when that's nothing, or they
    /// are hidden and never read any before.
    pub read: Option<u64>,
    pub seen: Option<u64>,
    /// The newest one that isn't deleted.
    pub last: Option<Message>,
    /// The highest `Message::changed` in it.
    pub changed: u64,
}

/// What can be done in a chat. `friend` is always the id of the other one.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Do {
    Write {
        friend: String,
        /// Made up once for each message, so that sending it twice gives one.
        mark: String,
        words: String,
        #[serde(default)]
        reply: Option<u64>,
    },
    Edit {
        friend: String,
        at: u64,
        words: String,
    },
    Delete {
        friend: String,
        at: u64,
    },
    React {
        friend: String,
        at: u64,
        emoji: String,
        on: bool,
    },
    Pin {
        friend: String,
        at: u64,
        on: bool,
    },
    /// You read up to here.
    Read {
        friend: String,
        at: u64,
    },
    /// Again every few seconds, for as long as you write.
    Writing {
        friend: String,
    },
    /// Try one again that couldn't be sent, or forget it. Only `cup` knows of those.
    Again {
        mark: String,
    },
    Forget {
        mark: String,
    },
}

impl Do {
    pub fn friend(&self) -> &str {
        match self {
            Self::Write { friend, .. }
            | Self::Edit { friend, .. }
            | Self::Delete { friend, .. }
            | Self::React { friend, .. }
            | Self::Pin { friend, .. }
            | Self::Read { friend, .. }
            | Self::Writing { friend } => friend,
            Self::Again { .. } | Self::Forget { .. } => "",
        }
    }
}

/// What can be looked up in chats.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "look", rename_all = "kebab-case")]
pub enum LookUp {
    /// The newest, or those before, after or around one. The newest comes last.
    Page {
        friend: String,
        #[serde(default)]
        near: Near,
        #[serde(default = "page")]
        many: usize,
    },
    Pins {
        friend: String,
    },
    /// Part of a word is enough. In every chat when no friend is named.
    Search {
        words: String,
        #[serde(default)]
        friend: Option<String>,
        /// Going on from the last one that was found.
        #[serde(default)]
        before: Option<u64>,
    },
}

#[derive(Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Near {
    #[default]
    Newest,
    Before(u64),
    After(u64),
    Around(u64),
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub messages: Vec<Message>,
    pub older: bool,
    pub newer: bool,
}

fn page() -> usize {
    PAGE
}

/// How it went. Every `why` is in words to show.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "went", rename_all = "kebab-case")]
pub enum Told {
    Done,
    No {
        why: String,
    },
    /// Not their fault, and worth trying again.
    Trouble {
        why: String,
    },
    Page(Page),
    /// The newest first.
    Matches {
        matches: Vec<Match>,
    },
}

/// One that was found, and whose chat it's in.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Match {
    pub friend: String,
    pub message: Message,
}

/// Something you wrote that isn't sent yet.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Unsent {
    pub mark: String,
    pub friend: String,
    pub words: String,
    pub reply: Option<u64>,
    /// None while it's still being tried.
    pub why: Option<String>,
}

// What a message says must never end up in a log.
macro_rules! says_nothing {
    ($($name:ident),*) => {
        $(impl fmt::Debug for $name {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                out.write_str(stringify!($name))
            }
        })*
    };
}

says_nothing!(
    Message, Reply, Reaction, Chat, Do, LookUp, Page, Told, Match, Unsent
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_screen_asks_of_a_chat_keeps_its_shape() {
        let write = r#"{"do":"write","friend":"a","mark":"m","words":"hey","reply":null}"#;
        let read: Do = serde_json::from_str(write).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), write);
        assert_eq!(read.friend(), "a");
        assert_eq!(format!("{read:?}"), "Do");

        for (near, wanted) in [
            (r#""newest""#, Near::Newest),
            (r#"{"before":5}"#, Near::Before(5)),
            (r#"{"around":5}"#, Near::Around(5)),
        ] {
            let page = format!(r#"{{"look":"page","friend":"a","near":{near}}}"#);
            let wanted = LookUp::Page {
                friend: "a".to_string(),
                near: wanted,
                many: PAGE,
            };
            assert!(serde_json::from_str::<LookUp>(&page).unwrap() == wanted);
        }
    }
}
