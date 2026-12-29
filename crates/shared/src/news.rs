use serde::{Deserialize, Serialize};

use crate::{Chat, Device, DirectWith, Friends, Message, Themes, Unsent};

/// What a screen hears from `cup` by itself, one to a line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum News {
    /// Whether Astral can be reached. Always first, and at every change.
    Line {
        connected: bool,
    },
    /// The whole list, at first and whenever something in it is different.
    Friends(Friends),
    /// This page may look different now: a friend's, or their own by their own id. What
    /// changed while Astral was away isn't said.
    Profile {
        of: String,
    },
    /// Every chat, each time Astral is there again and when a friendship begins or ends.
    /// `you` is their own id.
    Chats {
        you: String,
        chats: Vec<Chat>,
    },
    /// A new message, or one that changed. `Chat` always follows.
    Message {
        friend: String,
        message: Message,
    },
    Chat {
        chat: Chat,
    },
    /// For the next five seconds.
    Writing {
        friend: String,
    },
    /// Everyone there or waited for to pass files straight, at first and at every change. While a file
    /// goes, a few times a second.
    Direct {
        with: Vec<DirectWith>,
    },
    /// All that isn't sent yet, at every change.
    Waiting {
        messages: Vec<Unsent>,
    },
    /// A phone took the code that this computer shows. What it shows has to be typed here.
    Phone {
        asking: String,
        #[serde(flatten)]
        device: Device,
        until: i64,
    },
    /// Their list of devices is different.
    Devices {
        /// When someone has just signed in.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new: Option<Device>,
    },
    /// All their themes, each time Astral is there again and at every change.
    Themes(Themes),
    /// The same, for how many quick notes can be fetched.
    Notes {
        waiting: u32,
    },
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{Other, Status};

    #[test]
    fn what_a_screen_hears_keeps_its_shape() {
        let line = serde_json::to_string(&News::Line { connected: true }).unwrap();
        assert_eq!(line, r#"{"says":"line","connected":true}"#);

        let anju = Other {
            id: "a".to_string(),
            name: "Anju".to_string(),
            since: 1,
            status: Some(Status::Online),
            picture: Some("1.png".to_string()),
            look: BTreeMap::from([("name-font".to_string(), "rune".to_string())]),
            ..Other::default()
        };
        let friends = News::Friends(Friends {
            code: "1234-5678-9012-3456".to_string(),
            old: None,
            status: Status::Online,
            online: vec![anju],
            offline: Vec::new(),
            asking: Vec::new(),
            asked: Vec::new(),
            blocked: Vec::new(),
        });
        let line = r#"{"says":"friends","code":"1234-5678-9012-3456","status":"online","online":[{"id":"a","name":"Anju","since":1,"status":"online","picture":"1.png","look":{"name-font":"rune"}}],"offline":[],"asking":[],"asked":[],"blocked":[]}"#;
        assert_eq!(serde_json::to_string(&friends).unwrap(), line);
        assert_eq!(serde_json::from_str::<News>(line).unwrap(), friends);
    }
}
