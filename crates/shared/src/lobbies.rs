use serde::{Deserialize, Serialize};

use crate::{Call, CallSeat, Do, LookUp, Spot};

/// The largest `Say`. A whole table of today's largest games fits.
pub const LARGEST_SAID: usize = 64 * 1024;
/// The largest place.
pub const LARGEST_PLACE: usize = 1024;
/// The largest match that is kept.
pub const LARGEST_KEPT: usize = 256 * 1024;
pub const MOST_SEATS: u8 = 16;
/// How long a seat waits for someone who dropped out of a match, in seconds.
pub const SEAT_WAITS: u32 = 90;
const LONGEST_WAIT: u32 = 30 * 24 * 60 * 60;
const LONGEST_WORD: usize = 64;

/// What a program on someone's computer asks of the lobbies, one to a line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Play {
    /// Hear `Heard::Yours` now, and whenever it changes.
    Watch,
    Make(Make),
    /// Say yes to an invite, or come back to a lobby they are in.
    Join {
        lobby: String,
        game: String,
        version: String,
    },
    /// Say no to an invite.
    Decline {
        lobby: String,
    },
    Invite {
        friend: String,
    },
    /// An invite of theirs that wasn't answered yet, from whatever program.
    TakeBack {
        lobby: String,
        friend: String,
    },
    /// The host only. Whoever sits there takes the seat this leaves.
    Seat {
        host: u64,
        who: String,
        seat: u8,
    },
    /// The host only. While a match runs, whoever is new waits for the next one.
    Running {
        host: u64,
        on: bool,
    },
    /// Sure to come, once and in order.
    Say(Say),
    /// Only the newest counts.
    Place(Say),
    /// The host only. Kept for whoever hosts next.
    Keep {
        host: u64,
        version: u64,
        block: String,
    },
    /// For good, unlike a program that just closes. Another of theirs when it's named.
    Leave {
        #[serde(default)]
        lobby: Option<String>,
    },
}

impl Play {
    /// The word for it in `Heard::No`.
    pub fn word(&self) -> &'static str {
        match self {
            Self::Watch => "watch",
            Self::Make(_) => "make",
            Self::Join { .. } => "join",
            Self::Decline { .. } => "decline",
            Self::Invite { .. } => "invite",
            Self::TakeBack { .. } => "take-back",
            Self::Seat { .. } => "seat",
            Self::Running { .. } => "running",
            Self::Say(_) => "say",
            Self::Place(_) => "place",
            Self::Keep { .. } => "keep",
            Self::Leave { .. } => "leave",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Make {
    pub game: String,
    pub version: String,
    pub seats: u8,
    /// How long a seat waits for someone who dropped out of a match, in seconds.
    #[serde(default = "seat_waits")]
    pub waits: u32,
    /// Whether someone else hosts a running match when the host is gone. Not for a
    /// game where the host sees what the others can't.
    #[serde(default = "yes")]
    pub moves: bool,
}

fn seat_waits() -> u32 {
    SEAT_WAITS
}

fn yes() -> bool {
    true
}

impl Make {
    pub fn makes_sense(&self) -> bool {
        let word = |word: &str| {
            !word.is_empty() && word.len() <= LONGEST_WORD && !word.chars().any(char::is_control)
        };
        word(&self.game)
            && word(&self.version)
            && (1..=MOST_SEATS).contains(&self.seats)
            && (1..=LONGEST_WAIT).contains(&self.waits)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Say {
    #[serde(default)]
    pub to: To,
    /// The host's number, when it's the host who says it. Astral drops an old one's.
    #[serde(default)]
    pub host: Option<u64>,
    /// Up to the game. Astral never looks inside.
    pub what: String,
}

/// Nobody ever hears themself.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum To {
    #[default]
    All,
    Host,
    One(String),
}

/// What a program hears, one to a line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum Heard {
    /// Whether Astral can be reached. Always first, and at every change.
    Line { connected: bool },
    Yours {
        invites: Vec<Invite>,
        lobbies: Vec<InLobby>,
        /// The invites they sent, until someone comes in or the time is over.
        #[serde(default)]
        sent: Vec<SentInvite>,
    },
    /// The whole of it, at every change.
    Lobby(Lobby),
    Said {
        from: String,
        host: Option<u64>,
        what: String,
    },
    Place {
        from: String,
        host: Option<u64>,
        what: String,
    },
    /// Something may have been missed for good. A guest asks the host for the whole of
    /// it, and the host tells everyone.
    Behind,
    /// To a host who takes over or comes back.
    Kept {
        host: u64,
        version: u64,
        block: String,
    },
    No {
        /// The `do` that didn't work.
        to: String,
        why: Why,
    },
    /// This program isn't in a lobby any more.
    Gone { why: End },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lobby {
    pub id: String,
    pub game: String,
    pub version: String,
    pub seats: u8,
    pub running: bool,
    /// Who is reading this.
    pub you: String,
    pub host: Host,
    /// Whoever came first is first.
    pub people: Vec<Member>,
    /// Asked by whoever is reading this, and not here yet.
    pub invited: Vec<Invited>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Host {
    pub who: String,
    /// One higher with every new host.
    pub number: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    /// None while they wait for the next match.
    pub seat: Option<u8>,
    /// False when their line dropped. Someone who left isn't in the list.
    pub here: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Invited {
    pub id: String,
    pub name: String,
    pub declined: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Invite {
    pub lobby: String,
    pub game: String,
    pub version: String,
    /// The friend who asks.
    pub from: String,
    pub name: String,
    /// The names of those in it whom the reader blocked.
    pub blocked: Vec<String>,
    /// When it runs out, in seconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SentInvite {
    pub lobby: String,
    pub game: String,
    pub version: String,
    /// The friend who is asked.
    pub to: String,
    pub name: String,
    pub until: i64,
    pub declined: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InLobby {
    pub lobby: String,
    pub game: String,
    pub version: String,
    pub running: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    NotConnected,
    /// Not there, or not for them. Astral never says which.
    NotThere,
    OtherVersion,
    Full,
    NotFriends,
    /// Not any more, or never.
    NotHost,
    /// They are waiting for the next match.
    Waiting,
    NotInOne,
    AlreadyInOne,
    TooMuch,
    /// For a match, in what its host may keep on Astral. The match itself goes on.
    NoRoom,
    NotUnderstood,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum End {
    /// They left.
    Left,
    /// Their seat waited long enough, or nobody is left to host.
    Over,
    /// They came in from another program or computer.
    Elsewhere,
}

/// What `cup` says over its line to Astral. A `talk` is one program on its computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum ToAstral {
    Play {
        talk: u32,
        play: Play,
    },
    /// Counted from 1 by `cup`, which says it again until Astral has it.
    Say {
        talk: u32,
        count: u64,
        say: Say,
    },
    /// The line dropped, and is back.
    Back {
        talk: u32,
        lobby: String,
        chair: String,
        run: String,
        /// The last `n` that was heard.
        after: u64,
    },
    /// The program closed.
    Closed {
        talk: u32,
    },
    /// Hear of friends and chats for as long as this line is open.
    Friends,
    /// `ask` is a number that comes back with the answer.
    Do {
        ask: u32,
        what: Do,
    },
    LookUp {
        ask: u32,
        what: LookUp,
    },
    /// Waits for this friend to talk straight to them. Without a spot it's over.
    Straight {
        friend: String,
        spot: Option<Spot>,
    },
    /// A program hears of calls until it closes. With its place, when the line dropped
    /// while it was in one.
    Calls {
        talk: u32,
        seat: Option<CallSeat>,
    },
    Call {
        talk: u32,
        call: Call,
    },
    /// It left the call while the line was gone.
    LeaveCall {
        seat: CallSeat,
    },
    /// The program closed, and so left any call.
    CallsClosed {
        talk: u32,
    },
    /// Nobody is at this computer, or somebody is again. When nobody is at any of theirs,
    /// friends see them as away.
    Idle {
        on: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is<T>(what: T, text: &str)
    where
        T: Serialize + for<'a> Deserialize<'a> + PartialEq + std::fmt::Debug,
    {
        assert_eq!(serde_json::to_string(&what).unwrap(), text);
        assert_eq!(serde_json::from_str::<T>(text).unwrap(), what);
    }

    #[test]
    fn what_a_program_writes_keeps_its_shape() {
        let say = |to, host| Say {
            to,
            host,
            what: "e2".to_string(),
        };
        is(Play::Watch, r#"{"do":"watch"}"#);
        is(
            Play::TakeBack {
                lobby: "one".to_string(),
                friend: "kafei".to_string(),
            },
            r#"{"do":"take-back","lobby":"one","friend":"kafei"}"#,
        );
        is(
            Play::Say(say(To::One("anju".to_string()), Some(3))),
            r#"{"do":"say","to":{"one":"anju"},"host":3,"what":"e2"}"#,
        );
        let short = r#"{"do":"say","what":"e2"}"#;
        let read: Play = serde_json::from_str(short).unwrap();
        assert_eq!(read, Play::Say(say(To::All, None)));

        let make = r#"{"do":"make","game":"connect-four","version":"6.0.0","seats":2}"#;
        let Play::Make(make) = serde_json::from_str(make).unwrap() else {
            panic!("not a make");
        };
        assert!(make.makes_sense() && make.moves);
        assert_eq!(make.waits, SEAT_WAITS);
        let leave: Play = serde_json::from_str(r#"{"do":"leave"}"#).unwrap();
        assert_eq!(leave, Play::Leave { lobby: None });
    }

    #[test]
    fn what_a_program_hears_keeps_its_shape() {
        is(
            Heard::Line { connected: true },
            r#"{"says":"line","connected":true}"#,
        );
        is(Heard::Behind, r#"{"says":"behind"}"#);
        // As an Astral from before says it.
        let yours = r#"{"says":"yours","invites":[],"lobbies":[]}"#;
        let empty = Heard::Yours {
            invites: Vec::new(),
            lobbies: Vec::new(),
            sent: Vec::new(),
        };
        assert_eq!(serde_json::from_str::<Heard>(yours).unwrap(), empty);
        is(
            Heard::No {
                to: "join".to_string(),
                why: Why::OtherVersion,
            },
            r#"{"says":"no","to":"join","why":"other-version"}"#,
        );
    }

    #[test]
    fn a_lobby_nobody_could_play_in_makes_no_sense() {
        let make = Make {
            game: "chess".to_string(),
            version: "1.0.0".to_string(),
            seats: 2,
            waits: SEAT_WAITS,
            moves: true,
        };
        assert!(make.makes_sense());
        let bad = [
            Make {
                seats: 0,
                ..make.clone()
            },
            Make {
                seats: 17,
                ..make.clone()
            },
            Make {
                waits: 0,
                ..make.clone()
            },
            Make {
                game: String::new(),
                ..make.clone()
            },
            Make {
                version: "1\n".to_string(),
                ..make
            },
        ];
        assert!(!bad.iter().any(Make::makes_sense));
    }
}
