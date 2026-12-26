use std::fmt;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use tokio::task::spawn_blocking;

use crate::local::{Answer, Ask, ask};
use crate::name::Typed;
use crate::stay::{Began, start};
use crate::{Cup, Keys};

/// `cup` is on.
#[derive(Debug, Clone, PartialEq)]
pub struct On {
    pub name: String,
    pub how: How,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum How {
    New,
    Back,
    Already,
    /// On already, and without a line to Astral right now.
    Trying,
}

/// Why it isn't, when that's something people run into.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotOn {
    /// Signing in is needed first, and wasn't allowed.
    SignedOut,
    /// Nobody signed in for ten minutes.
    Nobody,
    TurnedDown,
    NoAstral,
}

impl fmt::Display for NotOn {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::SignedOut => "You aren't signed in",
            Self::Nobody => "Nobody signed in",
            Self::TurnedDown => "Signing in didn't work",
            Self::NoAstral => "Astral can't be reached",
        })
    }
}

/// Whoever is signing in, at a terminal or a screen.
pub(crate) trait Guest {
    /// Whether they may be asked to sign in.
    fn is_there(&self) -> bool {
        true
    }
    /// This page is open in their browser.
    fn browser(&self, page: &str);
    /// What they want to be called, or None for the suggested name. `why` is what was
    /// wrong with the last one.
    async fn name(&self, suggested: Option<&str>, why: Option<&str>) -> Result<Option<String>>;
}

impl Cup {
    /// Turns `cup` on, signing in first when that's needed. Says how it went.
    pub async fn on(&self) -> Result<String> {
        let On { name, how } = self.on_with(&Typed(self)).await.map_err(|error| {
            match error.downcast_ref::<NotOn>() {
                Some(not @ (NotOn::Nobody | NotOn::TurnedDown)) => {
                    anyhow!("{not}. Type cup on to try again.")
                }
                _ => error,
            }
        })?;
        Ok(match how {
            How::New => format!("Welcome to Bombers, {name}!"),
            How::Back => format!("Welcome back, {name}!"),
            How::Already => format!("You're already connected, {name}."),
            How::Trying => format!("Astral can't be reached right now, {name}. Still trying."),
        })
    }

    pub(crate) async fn on_with(&self, guest: &impl Guest) -> Result<On> {
        if let Some(on) = self.already().await? {
            return Ok(on);
        }
        if let Some(key) = self.keys(|keys| keys.load()).await?
            && let Some(on) = self.begin(&key, How::Back).await?
        {
            return Ok(on);
        }
        if !guest.is_there() {
            bail!(NotOn::SignedOut);
        }
        let (key, new) = self.sign_in(guest).await?;
        let save = key.clone();
        self.keys(move |keys| keys.save(&save)).await?;
        let how = if new { How::New } else { How::Back };
        let on = self.begin(&key, how).await?;
        on.context("Astral didn't accept the sign-in it just gave")
    }

    async fn already(&self) -> Result<Option<On>> {
        let Some(Answer::On { name, connected }) = ask(&self.home, &Ask::Who).await? else {
            return Ok(None);
        };
        let how = if connected { How::Already } else { How::Trying };
        Ok(Some(On { name, how }))
    }

    /// None when Astral doesn't accept the key.
    async fn begin(&self, key: &str, how: How) -> Result<Option<On>> {
        match start(self, key).await? {
            Began::On { name } => Ok(Some(On { name, how })),
            Began::Already => {
                let on = self.already().await?;
                Ok(Some(on.context("cup is being turned on already")?))
            }
            Began::Refused => Ok(None),
            Began::Away { why } => Err(anyhow!(why).context(NotOn::NoAstral)),
            Began::Failed { why } => bail!("{why}"),
        }
    }

    // The password store can wait on the person, to unlock it.
    async fn keys<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn Keys) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let keys = Arc::clone(&self.keys);
        spawn_blocking(move || work(keys.as_ref())).await?
    }
}
