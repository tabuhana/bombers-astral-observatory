use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use keyring::{Entry, Error};
use url::Url;

use crate::Home;

/// Where the key that says who you are is kept.
pub trait Keys: Send + Sync {
    fn load(&self) -> Result<Option<String>>;
    fn save(&self, key: &str) -> Result<()>;
}

/// The computer's own password store. A made-up Astral never touches that.
pub fn keys_for(home: &Home) -> Arc<dyn Keys> {
    if home.is_made_up() {
        return Arc::new(MadeUpKeys(home.folder.join("made-up.key")));
    }
    Arc::new(SystemKeys::new(&home.astral))
}

/// The key to a made-up Astral opens nothing else, so it can lie in the folder.
struct MadeUpKeys(PathBuf);

impl Keys for MadeUpKeys {
    fn load(&self) -> Result<Option<String>> {
        match fs::read_to_string(&self.0) {
            Ok(key) => Ok(Some(key)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).context("your sign-in couldn't be read"),
        }
    }

    fn save(&self, key: &str) -> Result<()> {
        fs::write(&self.0, key).context("your sign-in couldn't be saved")
    }
}

/// Never a plain file.
struct SystemKeys {
    astral: String,
}

impl SystemKeys {
    fn new(astral: &Url) -> Self {
        Self {
            astral: astral.to_string(),
        }
    }

    fn entry(&self) -> Result<Entry> {
        if let Err(error) = Entry::store_status() {
            bail!("this computer's password store can't be used: {error}");
        }
        Ok(Entry::new("cup", &self.astral)?)
    }
}

impl Keys for SystemKeys {
    fn load(&self) -> Result<Option<String>> {
        match self.entry()?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(Error::NoEntry) => Ok(None),
            Err(error) => Err(error).context("your sign-in couldn't be read"),
        }
    }

    fn save(&self, key: &str) -> Result<()> {
        let saved = self.entry()?.set_password(key);
        saved.context("your sign-in couldn't be saved")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_made_up_astral_has_its_key_in_the_folder() {
        let folder = tempfile::tempdir().unwrap();
        let home = |astral| Home::new(folder.path().to_path_buf(), astral).unwrap();
        let made_up = home("http://127.0.0.1:4000");
        assert_eq!(keys_for(&made_up).load().unwrap(), None);
        keys_for(&made_up).save("mine").unwrap();
        assert_eq!(keys_for(&made_up).load().unwrap().unwrap(), "mine");

        assert!(Home::alone(folder.path().into()).unwrap().is_made_up());
        assert!(!home("https://astral.example.com").is_made_up());
    }
}
