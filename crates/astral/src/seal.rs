//! Encrypts what messages say before it's on a disk, with a key that is in no copy.

use anyhow::{Context, Result, anyhow, ensure};
use aws_lc_rs::aead::{AES_256_GCM, Aad, NONCE_LEN, Nonce, RandomizedNonceKey};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;

const KEY: usize = 32;

pub struct Seal(RandomizedNonceKey);

impl Seal {
    /// How much bigger something is once it's encrypted.
    pub const ADDS: u64 = (NONCE_LEN + 16) as u64;

    pub fn new(key: &str) -> Result<Self> {
        let key = BASE64_STANDARD.decode(key.trim());
        let key = key.ok().context("the key for messages is not a key")?;
        ensure!(key.len() == KEY, "the key for messages is not a key");
        let key = RandomizedNonceKey::new(&AES_256_GCM, &key);
        Ok(Self(key.map_err(|_| {
            anyhow!("the key for messages is not a key")
        })?))
    }

    /// `place` is what it belongs to. In any other place it doesn't open.
    pub fn seal(&self, place: &str, what: &[u8]) -> Result<Vec<u8>> {
        let mut sealed = what.to_vec();
        let nonce = self
            .0
            .seal_in_place_append_tag(Aad::from(place), &mut sealed)
            .map_err(|_| anyhow!("a message couldn't be encrypted"))?;
        Ok([nonce.as_ref().as_slice(), &sealed].concat())
    }

    pub fn open(&self, place: &str, sealed: &[u8]) -> Result<Vec<u8>> {
        let wrong = || anyhow!("a message doesn't open with this key");
        let (nonce, sealed) = sealed.split_at_checked(NONCE_LEN).ok_or_else(wrong)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| wrong())?;
        let mut what = sealed.to_vec();
        let opened = self.0.open_in_place(nonce, Aad::from(place), &mut what);
        let size = opened.map_err(|_| wrong())?.len();
        what.truncate(size);
        Ok(what)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_key_in_the_same_place_opens_it() {
        let seal = |byte| Seal::new(&BASE64_STANDARD.encode([byte; KEY])).unwrap();
        let sealed = seal(1).seal("anju kafei 1", b"dinner?").unwrap();

        assert!(!sealed.windows(6).any(|part| part == b"dinner"));
        assert_eq!(sealed.len() as u64, 7 + Seal::ADDS);
        assert_ne!(sealed, seal(1).seal("anju kafei 1", b"dinner?").unwrap());
        assert_eq!(seal(1).open("anju kafei 1", &sealed).unwrap(), b"dinner?");
        assert!(seal(2).open("anju kafei 1", &sealed).is_err());
        assert!(seal(1).open("anju kafei 2", &sealed).is_err());
        let mut broken = sealed.clone();
        broken[NONCE_LEN] ^= 1;
        assert!(seal(1).open("anju kafei 1", &broken).is_err());
        assert!(seal(1).open("anju kafei 1", &sealed[..5]).is_err());
        for bad in ["", "short", "?"] {
            assert!(Seal::new(bad).is_err());
        }
    }
}
