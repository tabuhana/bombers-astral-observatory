use serde::{Deserialize, Serialize};

use crate::FILES;

/// Where the Bombers from before Astral asks for this one, when somebody there goes over.
pub const GET: &str = "/get";
/// What it asks for first, and what the `Offer` is called in the library's bucket.
pub const OFFER: &str = "bombers.json";

/// The one Bombers that is there for the old one. The program lies with the library's files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub number: u32,
    /// Its SHA-256.
    pub file: String,
    pub size: u64,
    /// Made by the user with the old one's update key.
    pub signature: String,
}

/// The same in the words of the old one's updater.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offered {
    pub version: String,
    pub size: u64,
    pub url: String,
    pub signature: String,
}

impl Offer {
    /// The old one takes it under this name only.
    pub fn name(&self) -> String {
        format!("Bombers-{}.exe", self.number)
    }

    pub fn place(&self) -> String {
        format!("{FILES}/{}", self.file)
    }

    /// `astral` is its address, without a / at the end.
    pub fn offered(self, astral: &str) -> Offered {
        Offered {
            version: format!("{}.0.0", self.number),
            url: format!("{astral}{GET}/{}", self.name()),
            size: self.size,
            signature: self.signature,
        }
    }
}

/// 27 for `Bombers-27.exe`, and None for anything written differently.
pub fn number_in(name: &str) -> Option<u32> {
    let number = name.strip_prefix("Bombers-")?.strip_suffix(".exe")?;
    let whole: u32 = number.parse().ok()?;
    (whole > 0 && whole.to_string() == number).then_some(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_agreed_name_has_a_number() {
        assert_eq!(number_in("Bombers-27.exe"), Some(27));
        for other in [
            "Bombers.exe",
            "bombers-27.exe",
            "Bombers-027.exe",
            "Bombers-+27.exe",
            "Bombers-0.exe",
            "Bombers-27 (1).exe",
            "Bombers-27.exe.sig",
            "install-bombers-27.exe",
        ] {
            assert_eq!(number_in(other), None, "{other}");
        }
    }
}
