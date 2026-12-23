use std::fs::{DirBuilder, File, TryLockError};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use url::{Host, Url};

const ASTRAL: &str = "https://bombers.hanascript.com";
pub const FOLDER: &str = "CUP_HOME";
pub const ADDRESS: &str = "CUP_ASTRAL";

/// Where `cup` keeps its things, and which Astral it talks to.
pub struct Home {
    pub folder: PathBuf,
    pub astral: Url,
}

impl Home {
    pub fn find() -> Result<Self> {
        let folder = match std::env::var_os(FOLDER) {
            Some(folder) => PathBuf::from(folder),
            None => dirs::data_local_dir()
                .context("this computer has no data folder")?
                .join("communion"),
        };
        let astral = std::env::var(ADDRESS).unwrap_or_else(|_| ASTRAL.to_string());
        Self::new(folder, &astral)
    }

    pub fn new(folder: PathBuf, astral: &str) -> Result<Self> {
        let folder = std::path::absolute(folder)?;
        let astral = Url::parse(astral).with_context(|| format!("{astral} is not an address"))?;
        if !private(&astral) {
            bail!("{astral} isn't private: Astral's address has to start with https");
        }
        make(&folder).with_context(|| format!("could not make {}", folder.display()))?;
        Ok(Self { folder, astral })
    }

    /// Held by the one `cup` that is on. None when another has it.
    pub fn claim(&self) -> Result<Option<File>> {
        let file = File::create(self.folder.join("cup.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

// A key sent any other way could be read by anyone in between.
fn private(astral: &Url) -> bool {
    let here = match astral.host() {
        Some(Host::Ipv4(host)) => host.is_loopback(),
        Some(Host::Ipv6(host)) => host.is_loopback(),
        _ => false,
    };
    astral.scheme() == "https" || (astral.scheme() == "http" && here)
}

fn make(folder: &Path) -> std::io::Result<()> {
    let mut maker = DirBuilder::new();
    maker.recursive(true);
    // Whoever can reach the socket in here can turn `cup` off.
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
    maker.create(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_only_ever_travels_privately() {
        let private = |address| private(&Url::parse(address).unwrap());

        assert!(private("https://bombers.example.com"));
        assert!(private("http://127.0.0.1:4000"));
        assert!(!private("http://bombers.example.com"));
        assert!(!private("http://127.0.0.1.example.com"));
        assert!(!private("ftp://127.0.0.1"));
    }

    #[test]
    fn only_one_cup_is_on() {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path().join("new"), ASTRAL).unwrap();
        let first = home.claim().unwrap();

        assert!(first.is_some() && home.claim().unwrap().is_none());
        drop(first);
        assert!(home.claim().unwrap().is_some());
    }
}
