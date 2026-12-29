use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Status;

/// Where friends are listed and changed.
pub const FRIENDS: &str = "/friends";

/// Everyone someone knows here. Only they ever see it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Friends {
    /// Their own friend code.
    pub code: String,
    /// Their own id on the old server, when they have one there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old: Option<String>,
    /// What they let friends see.
    #[serde(default)]
    pub status: Status,
    pub online: Vec<Other>,
    pub offline: Vec<Other>,
    /// Want to be their friend.
    pub asking: Vec<Other>,
    /// They want to be friends with.
    pub asked: Vec<Other>,
    pub blocked: Vec<Other>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Other {
    pub id: String,
    pub name: String,
    /// When they came into this list, in seconds since 1970.
    pub since: i64,
    /// Only for a friend who is online.
    #[serde(default)]
    pub status: Option<Status>,
    /// The version of a friend's picture, when they have one and show it to whoever asks.
    #[serde(default)]
    pub picture: Option<String>,
    /// How a friend made their row look: `ROW`'s words, as in their profile. Only what
    /// they show whoever asks.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub look: BTreeMap<String, String>,
    /// Their id on the old server, when they have one there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old: Option<String>,
    /// The code of a friend who is on the old server too, to be friends there as well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Change {
    Add {
        code: String,
    },
    Accept {
        id: String,
    },
    Decline {
        id: String,
    },
    /// Ends a friendship, or takes back a request.
    Remove {
        id: String,
    },
    Block {
        id: String,
    },
    Unblock {
        id: String,
    },
}

/// How a `Change` went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "went", rename_all = "kebab-case")]
pub enum Changed {
    Done,
    /// There was nothing there to change.
    Gone,
    Asked {
        name: String,
    },
    /// They had asked too, so it's settled.
    Friends {
        name: String,
    },
    Already {
        name: String,
    },
    /// By whoever is asking, never the other way around.
    Blocked {
        name: String,
    },
    NoSuchCode,
    YourOwn,
}

/// A friend code as it is kept, however someone typed it.
pub fn friend_code(typed: &str) -> Option<String> {
    let digits: Vec<char> = typed
        .chars()
        .filter(|letter| !letter.is_whitespace() && *letter != '-')
        .collect();
    let good = digits.len() == 16 && digits.iter().all(char::is_ascii_digit);
    good.then(|| {
        let groups: Vec<String> = digits.chunks(4).map(|four| four.iter().collect()).collect();
        groups.join("-")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_can_be_typed_in_any_way() {
        let kept = "1234-5678-9012-3456";
        for typed in [kept, "1234567890123456", " 1234 5678 9012 3456\n"] {
            assert_eq!(friend_code(typed).unwrap(), kept);
        }
        for bad in ["", "Anju", "1234-5678-9012-345", "1234-5678-9012-34567"] {
            assert_eq!(friend_code(bad), None);
        }
    }
}
