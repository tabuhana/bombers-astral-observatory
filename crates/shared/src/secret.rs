use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

/// How long a fingerprint is.
pub const FINGERPRINT: usize = 43;

/// Impossible to guess, and safe to put in a web address.
pub fn new_secret() -> Result<String, getrandom::Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

/// Two of them, to compare by eye.
pub fn new_digits() -> Result<String, getrandom::Error> {
    loop {
        let mut byte = [0];
        getrandom::fill(&mut byte)?;
        // Every number is as likely as any other.
        if byte[0] < 200 {
            return Ok(format!("{:02}", byte[0] % 100));
        }
    }
}

/// Tells whether two secrets are the same, without giving the secret away.
pub fn fingerprint(secret: impl AsRef<[u8]>) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(secret))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_differ_and_fingerprints_hold() {
        let (one, other) = (new_secret().unwrap(), new_secret().unwrap());

        assert_ne!(one, other);
        assert_eq!(new_digits().unwrap().len(), 2);
        assert_eq!(fingerprint(&one).len(), FINGERPRINT);
        assert_eq!(fingerprint(&one), fingerprint(&one));
        assert_ne!(fingerprint(&one), fingerprint(&other));
        assert_ne!(fingerprint(&one), one);
    }
}
