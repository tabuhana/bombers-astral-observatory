//! Files that go straight between two friends, as a screen asks for them and shows them.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direct {
    /// Joining is the yes: what the friend sends is saved in `folder`.
    Join {
        friend: String,
        folder: PathBuf,
    },
    /// Closes it for both, and what isn't through is gone.
    Leave {
        friend: String,
    },
    /// `mark` is anything that this screen didn't use before.
    Send {
        friend: String,
        mark: String,
        file: PathBuf,
    },
    /// Whichever way it goes.
    Stop {
        friend: String,
        mark: String,
    },
    List,
}

/// How it is with one friend. Whoever isn't listed is neither there nor waited for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct With {
    pub friend: String,
    pub now: Between,
    pub files: Vec<Passing>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Between {
    /// The friend waits for this one to join.
    There,
    /// This one waits for the friend, or for the way to come back.
    Waiting,
    Open,
    /// Both were there and their routers didn't let them through.
    NoWay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Passing {
    pub mark: String,
    pub name: String,
    pub size: u64,
    /// How much of it has gone.
    pub here: u64,
    /// To the friend, and not from them.
    pub out: bool,
    pub now: Passes,
    /// Why not, in words to show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Where it was saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Passes {
    Waits,
    Goes,
    Done,
    Failed,
}

impl Passes {
    pub fn is_over(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::News;

    #[test]
    fn what_a_screen_says_and_hears_keeps_its_shape() {
        let file = Passing {
            mark: "1".to_string(),
            name: "mask.png".to_string(),
            size: 8,
            here: 4,
            out: true,
            now: Passes::Goes,
            why: None,
            place: None,
        };
        let with = vec![With {
            friend: "a".to_string(),
            now: Between::NoWay,
            files: vec![file],
        }];
        let line = r#"{"says":"direct","with":[{"friend":"a","now":"no-way","files":[{"mark":"1","name":"mask.png","size":8,"here":4,"out":true,"now":"goes"}]}]}"#;
        assert_eq!(serde_json::to_string(&News::Direct { with }).unwrap(), line);

        let join: Direct =
            serde_json::from_str(r#"{"join":{"friend":"a","folder":"/home"}}"#).unwrap();
        assert!(matches!(join, Direct::Join { .. }));
    }
}
