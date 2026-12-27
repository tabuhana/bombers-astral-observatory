//! The newest messages of each chat, for when Astral can't be reached. Never on disk.

use std::collections::HashMap;

use shared::{Chat, Message, Page};

/// How many of each chat.
pub const KEPT: usize = 200;

#[derive(Default)]
pub struct Recent(HashMap<String, Kept>);

struct Kept {
    messages: Vec<Message>,
    older: bool,
    changed: u64,
}

impl Recent {
    /// Forgets every other chat, and says of which ones something is missing.
    pub fn only(&mut self, chats: &[Chat]) -> Vec<String> {
        self.0
            .retain(|friend, _| chats.iter().any(|chat| chat.friend == *friend));
        let missing = chats.iter().filter(|chat| {
            let kept = self.0.get(&chat.friend);
            kept.is_none_or(|kept| kept.changed < chat.changed)
        });
        missing.map(|chat| chat.friend.clone()).collect()
    }

    /// The newest of one chat, as Astral has it.
    pub fn page(&mut self, friend: &str, page: Page) {
        let was = self.0.remove(friend);
        let mut kept = Kept {
            changed: 0,
            older: page.older,
            messages: page.messages,
        };
        for message in &kept.messages {
            kept.changed = kept.changed.max(message.changed);
        }
        let end = kept.messages.last().map_or(0, |last| last.at);
        // Something may have been said since Astral looked.
        for message in was.into_iter().flat_map(|was| was.messages) {
            if message.at > end || kept.has(message.at) {
                kept.heard(message);
            }
        }
        self.0.insert(friend.to_string(), kept);
    }

    pub fn heard(&mut self, friend: &str, message: Message) {
        let kept = self.0.entry(friend.to_string()).or_insert_with(|| Kept {
            messages: Vec::new(),
            older: message.changed > 1,
            changed: 0,
        });
        kept.heard(message);
    }

    pub fn newest(&self, friend: &str, many: usize) -> Option<Page> {
        let kept = self.0.get(friend)?;
        let from = kept.messages.len().saturating_sub(many);
        Some(Page {
            messages: kept.messages[from..].to_vec(),
            older: kept.older || from > 0,
            newer: false,
        })
    }
}

impl Kept {
    fn has(&self, at: u64) -> bool {
        self.find(at).is_ok()
    }

    fn find(&self, at: u64) -> Result<usize, usize> {
        self.messages
            .binary_search_by_key(&at, |message| message.at)
    }

    fn heard(&mut self, message: Message) {
        self.changed = self.changed.max(message.changed);
        for reply in self
            .messages
            .iter_mut()
            .filter_map(|one| one.reply.as_mut())
        {
            if reply.at == message.at {
                *reply = message.as_reply();
            }
        }
        match self.find(message.at) {
            Ok(here) if self.messages[here].changed <= message.changed => {
                self.messages[here] = message;
            }
            Ok(_) => {}
            // An older one than those that are kept.
            Err(0) if self.older && !self.messages.is_empty() => {}
            Err(here) => self.messages.insert(here, message),
        }
        if self.messages.len() > KEPT {
            self.messages.remove(0);
            self.older = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(at: u64, changed: u64, words: Option<&str>) -> Message {
        Message {
            at,
            by: "kafei".to_string(),
            mark: at.to_string(),
            changed,
            words: words.map(str::to_string),
            picture: None,
            file: None,
            call: None,
            edited: false,
            pinned: false,
            reply: None,
            reactions: Vec::new(),
        }
    }

    fn chat(changed: u64) -> Chat {
        Chat {
            friend: "kafei".to_string(),
            name: None,
            new: 0,
            read: None,
            seen: None,
            last: None,
            changed,
        }
    }

    fn page(messages: Vec<Message>) -> Page {
        Page {
            messages,
            older: true,
            newer: false,
        }
    }

    fn at(recent: &Recent) -> Vec<u64> {
        let newest = recent.newest("kafei", KEPT).unwrap();
        newest.messages.iter().map(|message| message.at).collect()
    }

    #[test]
    fn it_keeps_the_newest_of_every_chat_whatever_comes_first() {
        let mut recent = Recent::default();
        assert_eq!(recent.only(&[chat(3)]), ["kafei"]);
        recent.heard("kafei", message(30, 4, Some("new")));
        recent.page(
            "kafei",
            page(vec![message(10, 1, Some("a")), message(20, 3, Some("b"))]),
        );
        assert_eq!(at(&recent), [10, 20, 30]);
        assert!(recent.only(&[chat(4)]).is_empty());

        recent.heard("kafei", message(5, 5, None));
        assert_eq!(at(&recent), [10, 20, 30], "older than what is kept");
        recent.heard("kafei", message(20, 2, Some("late")));
        let words = |recent: &Recent| recent.newest("kafei", 2).unwrap().messages[0].words.clone();
        assert_eq!(words(&recent).unwrap(), "b", "an old one came late");

        recent.page("kafei", page(vec![message(90, 9, Some("z"))]));
        assert_eq!(at(&recent), [90], "what was between isn't known");
        assert_eq!(recent.only(&[chat(10)]), ["kafei"]);
        assert!(recent.only(&[]).is_empty());
        assert!(recent.newest("kafei", 1).is_none());
    }

    #[test]
    fn deleted_words_are_gone_from_the_answers_to_them_too() {
        let mut recent = Recent::default();
        let first = message(10, 1, Some("secret"));
        let mut answer = message(20, 2, Some("oh"));
        answer.reply = Some(first.as_reply());
        recent.heard("kafei", first);
        recent.heard("kafei", answer);
        recent.heard("kafei", message(10, 3, None));

        let newest = recent.newest("kafei", KEPT).unwrap();
        assert_eq!(newest.messages[0].words, None);
        assert_eq!(newest.messages[1].reply.as_ref().unwrap().words, None);
        assert!(!newest.older);
    }

    #[test]
    fn it_keeps_only_so_many() {
        let mut recent = Recent::default();
        for one in 1..=KEPT as u64 + 5 {
            recent.heard("kafei", message(one, one, Some("hey")));
        }
        assert_eq!(at(&recent).len(), KEPT);
        assert_eq!(at(&recent)[0], 6);
        assert!(recent.newest("kafei", KEPT).unwrap().older);
    }
}
