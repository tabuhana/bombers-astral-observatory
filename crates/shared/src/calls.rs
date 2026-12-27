use serde::{Deserialize, Serialize};

pub const MOST_IN_CALL: usize = 4;
/// The longest `words` that are passed on.
pub const LARGEST_PASSED: usize = 64 * 1024;

/// What a program on someone's computer asks of calls, one to a line. Whoever rings or
/// picks up is in the call with that program, until it closes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Call {
    Ring {
        friend: String,
        #[serde(default)]
        video: bool,
    },
    /// Whoever is in another call changes over.
    PickUp {
        call: String,
    },
    /// The caller isn't told.
    No {
        call: String,
    },
    /// Rings a friend into the call this program is in.
    AskIn {
        friend: String,
    },
    Leave,
    Pass {
        to: String,
        /// Theirs, as this program knows it.
        came: u64,
        /// Nobody but the other one looks inside.
        words: String,
    },
}

impl Call {
    /// The word for it in `CallHeard::No`.
    pub fn word(&self) -> &'static str {
        match self {
            Self::Ring { .. } => "ring",
            Self::PickUp { .. } => "pick-up",
            Self::No { .. } => "no",
            Self::AskIn { .. } => "ask-in",
            Self::Leave => "leave",
            Self::Pass { .. } => "pass",
        }
    }
}

/// What such a program hears, one to a line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum CallHeard {
    /// Whether Astral can be reached. Always first, and at every change.
    Line { connected: bool },
    /// The whole of it, at first and at every change.
    Now(CallNow),
    Passed {
        from: String,
        came: u64,
        words: String,
    },
    /// This program isn't in it any more.
    Over { call: String, why: CallEnd },
    No {
        /// The `do` that didn't work.
        to: String,
        why: CallWhy,
    },
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallNow {
    pub rings: Vec<Ringing>,
    /// The one this program is in.
    pub call: Option<InCall>,
    /// They are in a call with another program or computer.
    pub elsewhere: bool,
    /// Where a page asks how it's seen from outside. Only `cup` knows that.
    pub finder: Option<String>,
}

/// Someone rings whoever is reading this.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ringing {
    pub call: String,
    pub from: String,
    pub name: String,
    pub video: bool,
    /// In seconds since 1970.
    pub until: i64,
    /// Who is in it as well.
    pub people: Vec<CallPerson>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallPerson {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InCall {
    pub call: String,
    /// Who is reading this.
    pub you: String,
    pub video: bool,
    /// When a second one came in, in seconds since 1970.
    pub since: Option<i64>,
    pub people: Vec<Caller>,
    pub asked: Vec<Rung>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Caller {
    pub id: String,
    pub name: String,
    /// False when their line dropped. Someone who left isn't in the list.
    pub here: bool,
    /// Another one each time they come in or are back, and always a higher one. No two
    /// in a call have the same.
    pub came: u64,
}

/// Who is being rung.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rung {
    pub id: String,
    pub name: String,
    pub until: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CallEnd {
    /// They left.
    Left,
    /// Nobody picked up.
    Nobody,
    /// The others left.
    Done,
    /// They picked up or rang with another program or computer.
    Elsewhere,
    /// Their line was gone for too long.
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CallWhy {
    NotConnected,
    NotFriends,
    /// Not any more, or never.
    NotThere,
    InOne,
    NotInOne,
    ThereAlready,
    /// They aren't a friend of everyone in the call.
    NotAllFriends,
    /// Whoever is rung and may not be in it with someone. Astral never says with whom.
    Cannot,
    Full,
    TooMuch,
    NotUnderstood,
}

/// A program's place in a call, which only its own `cup` and Astral know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallSeat {
    pub call: String,
    pub chair: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_program_asks_of_calls_keeps_its_shape() {
        let friend = "kafei".to_string();
        for (call, text) in [
            (
                Call::Ring {
                    friend: friend.clone(),
                    video: true,
                },
                r#"{"do":"ring","friend":"kafei","video":true}"#,
            ),
            (
                Call::PickUp {
                    call: "one".to_string(),
                },
                r#"{"do":"pick-up","call":"one"}"#,
            ),
            (Call::Leave, r#"{"do":"leave"}"#),
            (
                Call::Pass {
                    to: friend.clone(),
                    came: 5,
                    words: "offer".to_string(),
                },
                r#"{"do":"pass","to":"kafei","came":5,"words":"offer"}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&call).unwrap(), text);
            assert_eq!(serde_json::from_str::<Call>(text).unwrap(), call);
        }
        let short: Call = serde_json::from_str(r#"{"do":"ring","friend":"kafei"}"#).unwrap();
        let video = false;
        assert_eq!(short, Call::Ring { friend, video });
    }

    #[test]
    fn what_a_program_hears_of_calls_keeps_its_shape() {
        let person = |id: &str, came| Caller {
            id: id.to_string(),
            name: id.to_uppercase(),
            here: true,
            came,
        };
        let now = CallHeard::Now(CallNow {
            rings: vec![Ringing {
                call: "two".to_string(),
                from: "cremia".to_string(),
                name: "Cremia".to_string(),
                video: true,
                until: 40,
                people: Vec::new(),
            }],
            call: Some(InCall {
                call: "one".to_string(),
                you: "anju".to_string(),
                video: false,
                since: Some(10),
                people: vec![person("anju", 1), person("kafei", 2)],
                asked: Vec::new(),
            }),
            elsewhere: false,
            finder: Some("stun:203.0.113.7:3478".to_string()),
        });
        let text = concat!(
            r#"{"says":"now","rings":[{"call":"two","from":"cremia","name":"Cremia","#,
            r#""video":true,"until":40,"people":[]}],"call":{"call":"one","you":"anju","#,
            r#""video":false,"since":10,"people":[{"id":"anju","name":"ANJU","here":true,"#,
            r#""came":1},{"id":"kafei","name":"KAFEI","here":true,"came":2}],"asked":[]},"#,
            r#""elsewhere":false,"finder":"stun:203.0.113.7:3478"}"#
        );
        assert_eq!(serde_json::to_string(&now).unwrap(), text);
        assert_eq!(serde_json::from_str::<CallHeard>(text).unwrap(), now);

        let over = CallHeard::Over {
            call: "one".to_string(),
            why: CallEnd::Nobody,
        };
        let text = r#"{"says":"over","call":"one","why":"nobody"}"#;
        assert_eq!(serde_json::to_string(&over).unwrap(), text);
        let no = CallHeard::No {
            to: "ask-in".to_string(),
            why: CallWhy::NotAllFriends,
        };
        let text = r#"{"says":"no","to":"ask-in","why":"not-all-friends"}"#;
        assert_eq!(serde_json::to_string(&no).unwrap(), text);
    }
}
