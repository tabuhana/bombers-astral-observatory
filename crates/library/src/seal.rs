use anyhow::{Context, Result};
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use shared::Sealed;

/// The key everything in the library is sealed with. It can't be printed by accident.
pub struct Seal(Ed25519KeyPair);

impl Seal {
    /// From a `shared::new_secret`, the way it's kept.
    pub fn new(secret: &str) -> Result<Self> {
        let key = BASE64_URL_SAFE_NO_PAD.decode(secret.trim()).ok();
        let key = key.and_then(|key| Ed25519KeyPair::from_seed_unchecked(&key).ok());
        Ok(Self(key.context("That isn't a key of the library.")?))
    }

    /// The half that checks a seal and can't make one. It's built into `cup`.
    pub fn public(&self) -> String {
        BASE64_URL_SAFE_NO_PAD.encode(self.0.public_key())
    }

    pub fn seal(&self, list: String) -> Sealed {
        let seal = BASE64_URL_SAFE_NO_PAD.encode(self.0.sign(list.as_bytes()));
        Sealed { list, seal }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::{List, new_secret};

    #[test]
    fn only_what_was_sealed_opens() {
        let secret = new_secret().unwrap();
        let (seal, other) = (
            Seal::new(&secret).unwrap(),
            Seal::new(&new_secret().unwrap()).unwrap(),
        );
        let list = List {
            number: 7,
            ..List::default()
        };
        let sealed = seal.seal(serde_json::to_string(&list).unwrap());

        assert_eq!(sealed.open(&seal.public()), Some(list));
        assert_eq!(Seal::new(&secret).unwrap().public(), seal.public());
        assert_eq!(sealed.open(&other.public()), None);
        assert_eq!(sealed.open("nonsense"), None);
        let changed = Sealed {
            list: sealed.list.replace('7', "8"),
            ..sealed
        };
        assert_eq!(changed.open(&seal.public()), None);
        assert!(Seal::new("nonsense").is_err());
    }
}
