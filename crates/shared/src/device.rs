use serde::{Deserialize, Serialize};

/// Where someone's devices are listed. One is signed out under it, by its id.
pub const DEVICES: &str = "/devices";
/// Where `cup` asks for a code that signs a phone in, and takes it back.
pub const PHONE_CODE: &str = "/devices/code";
/// Where `cup` says which digits the phone shows.
pub const PHONE_DIGITS: &str = "/devices/digits";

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
    Phone,
    /// One on a computer.
    Browser,
    /// Newer than whoever reads it. Nobody signs in as that.
    #[serde(other)]
    Other,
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
            Self::Phone => "phone",
            Self::Browser => "browser",
            Self::Other => "other",
        }
    }

    pub fn called(word: &str) -> Option<Self> {
        [Self::Pc, Self::Laptop, Self::Phone, Self::Browser]
            .into_iter()
            .find(|kind| kind.word() == word)
    }

    /// Whether it's there for the website, and not for `cup`.
    pub fn browses(self) -> bool {
        matches!(self, Self::Phone | Self::Browser)
    }
}

/// One of someone's own devices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignedIn {
    /// Only a name for it. It opens nothing.
    pub id: String,
    #[serde(flatten)]
    pub device: Device,
    /// Both in seconds since 1970.
    pub since: i64,
    pub used: i64,
    /// The one that asks.
    pub here: bool,
}

/// A code that signs one phone in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhoneCode {
    /// What the phone scans.
    pub address: String,
    /// In seconds since 1970.
    pub until: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Digits {
    /// Which phone, as `FromAstral::Phone` said.
    pub asking: String,
    /// What it shows. None when it isn't theirs.
    pub digits: Option<String>,
}

/// What became of a phone that asked to be let in.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LetIn {
    SignedIn,
    No,
    /// It took too long, or was never there.
    Over,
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

    #[test]
    fn a_kind_is_found_by_its_word() {
        for kind in [Kind::Pc, Kind::Laptop, Kind::Phone, Kind::Browser] {
            assert_eq!(Kind::called(kind.word()), Some(kind));
            let word = serde_json::to_string(&kind).unwrap();
            assert_eq!(word, format!("\"{}\"", kind.word()));
        }
        assert_eq!(Kind::called("fridge"), None);
    }

    #[test]
    fn a_kind_from_later_on_leaves_the_list_readable() {
        let list = r#"[{"id":"a1","name":"Hall","kind":"fridge","since":1,"used":2,"here":false},
            {"id":"a2","name":"Inn","kind":"pc","since":1,"used":2,"here":true}]"#;
        let list: Vec<SignedIn> = serde_json::from_str(list).unwrap();
        let kinds = list.iter().map(|one| one.device.kind);

        assert!(kinds.eq([Kind::Other, Kind::Pc]));
        assert!(!Kind::Other.browses());
    }

    #[test]
    fn a_device_in_the_list_keeps_its_shape() {
        let phone = SignedIn {
            id: "a1".to_string(),
            device: Device::new("iPhone", Kind::Phone),
            since: 1,
            used: 2,
            here: false,
        };
        let line = r#"{"id":"a1","name":"iPhone","kind":"phone","since":1,"used":2,"here":false}"#;
        assert_eq!(serde_json::to_string(&phone).unwrap(), line);
        assert_eq!(serde_json::from_str::<SignedIn>(line).unwrap(), phone);
    }
}
