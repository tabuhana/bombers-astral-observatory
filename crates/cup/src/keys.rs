use anyhow::{Context, Result, bail};
use keyring::{Entry, Error};
use url::Url;

/// Where the key that says who you are is kept.
pub trait Keys: Send + Sync {
    fn load(&self) -> Result<Option<String>>;
    fn save(&self, key: &str) -> Result<()>;
}

/// The computer's own password store: never a plain file.
pub struct SystemKeys {
    astral: String,
}

impl SystemKeys {
    pub fn new(astral: &Url) -> Self {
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
