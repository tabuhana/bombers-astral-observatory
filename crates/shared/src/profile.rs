use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Other, Place};

/// Where someone sees and changes their own profile. A friend's is under it, by id.
pub const PROFILE: &str = "/profile";

const LONGEST_GROUP: usize = 32;

/// Someone's own profile, with who sees what.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mine {
    pub name: String,
    pub things: Vec<Filled>,
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Filled {
    pub said: Said,
    pub shown: Shown,
}

/// A friend's profile: only what they show whoever asks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Theirs {
    pub name: String,
    pub things: Vec<Said>,
}

/// One thing someone says about themselves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Said {
    /// A `Thing`'s word. A newer Astral can have ones this `cup` doesn't know.
    pub what: String,
    /// For a picture, which version it is.
    pub text: String,
    pub place: Option<Place>,
}

/// Nobody, when it is neither everyone nor any group.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub everyone: bool,
    /// By name.
    pub groups: Vec<String>,
}

/// Some of someone's friends, for showing things to. The friends never know.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub friends: Vec<Other>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Edit {
    Fill {
        what: String,
        text: String,
    },
    /// A `Found`'s number. Also sets the time zone to the place's.
    Live {
        number: i64,
    },
    Clear {
        what: String,
    },
    /// Fills many at once, and clears those with nothing. All of them, or none.
    Dress {
        things: BTreeMap<String, Option<String>>,
    },
    Show {
        what: String,
        to: Shown,
    },
    /// Makes the group when there is none with that name.
    Join {
        group: String,
        friends: Vec<String>,
    },
    Leave {
        group: String,
        friends: Vec<String>,
    },
    /// It keeps who is in it and all it sees.
    Rename {
        group: String,
        to: String,
    },
    /// What only that group saw, nobody sees anymore.
    Drop {
        group: String,
    },
}

/// How an `Edit` went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "went", rename_all = "kebab-case")]
pub enum Edited {
    Done,
    /// There was nothing there to change.
    Gone,
    NoGroup {
        group: String,
    },
    /// Someone in it isn't a friend.
    NotFriends,
    TooMany,
    Wrong {
        why: String,
    },
}

/// A group's name as it will be kept, or what's wrong with it.
pub fn good_group(typed: &str) -> Result<String, String> {
    let name = typed.trim();
    let fits = (1..=LONGEST_GROUP).contains(&name.chars().count());
    if !fits || name.chars().any(char::is_control) {
        return Err(format!(
            "A group's name has 1 to {LONGEST_GROUP} characters."
        ));
    }
    // They already mean something when sharing.
    if ["all", "everyone", "nobody"].contains(&name.to_lowercase().as_str()) {
        return Err(format!("A group can't be called {name}."));
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_cant_be_everyone() {
        assert_eq!(good_group(" close ").unwrap(), "close");
        for bad in ["", "All", "Everyone", "nobody", "a\nb", &"x".repeat(33)] {
            assert!(good_group(bad).is_err(), "{bad:?}");
        }
    }
}
