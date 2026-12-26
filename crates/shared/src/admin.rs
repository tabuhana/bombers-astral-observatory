use serde::{Deserialize, Serialize};

/// Where admins see everyone, and decide things about them.
pub const ADMIN: &str = "/admin";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    #[default]
    None,
    Admin,
    /// Picked on the VPS. There's only one, who picks the admins.
    Owner,
}

/// What an admin sees.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Everyone {
    /// How many bytes someone may keep here, unless it says otherwise by their name.
    pub limit: u64,
    pub people: Vec<Someone>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Someone {
    pub id: String,
    pub name: String,
    /// In seconds since 1970.
    pub joined: i64,
    #[serde(default)]
    pub role: Role,
    pub used: u64,
    /// None for an admin, who has none.
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Decide {
    /// Makes someone an admin, or takes that back. Only the owner can.
    Admin { person: String, is: bool },
    /// How many bytes everyone may keep here.
    Limit { bytes: u64 },
    /// The same for one person. With None they get what everyone gets.
    LimitOf { person: String, bytes: Option<u64> },
}

/// How a `Decide` went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decided {
    Done,
    /// There is no such person, or it's the owner.
    Gone,
    OnlyOwner,
}
