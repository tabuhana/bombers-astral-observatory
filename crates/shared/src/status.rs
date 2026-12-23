use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Where someone says what friends see.
pub const STATUS: &str = "/status";

/// What friends see of someone who is connected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    #[default]
    Online,
    Away,
    Dnd,
    /// Connected, and hidden.
    Offline,
}

impl Status {
    pub const ALL: [Self; 4] = [Self::Online, Self::Away, Self::Dnd, Self::Offline];

    /// How it is typed and kept.
    pub fn word(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Away => "away",
            Self::Dnd => "dnd",
            Self::Offline => "offline",
        }
    }
}

impl FromStr for Status {
    type Err = String;

    fn from_str(word: &str) -> Result<Self, String> {
        let status = Self::ALL.into_iter().find(|status| status.word() == word);
        status.ok_or_else(|| format!("{word} isn't a status"))
    }
}
