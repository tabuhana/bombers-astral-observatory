use serde::{Deserialize, Serialize};

const LONGEST: usize = 64;

/// What someone is signed in on, so they can tell their own devices apart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Pc,
    Laptop,
}

impl Device {
    /// Tidied, because the name can come from anyone.
    pub fn new(name: &str, kind: Kind) -> Self {
        let name = name.chars().filter(|letter| !letter.is_control());
        Self {
            name: name.take(LONGEST).collect(),
            kind,
        }
    }
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Pc => "pc",
            Self::Laptop => "laptop",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_devices_name_is_short_and_on_one_line() {
        let long = format!("Inn\n{}", "x".repeat(100));
        let device = Device::new(&long, Kind::Pc);

        assert!(device.name.starts_with("Innx"));
        assert_eq!(device.name.len(), LONGEST);
    }
}
