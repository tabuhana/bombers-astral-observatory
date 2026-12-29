use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep};

use crate::beside::Beside;
use crate::local::{Answer, Ask, ask};
use crate::name::Typed;
use crate::stay::{Began, start};
use crate::{Cup, Keys, Stays};

const LONGEST_GOODBYE: Duration = Duration::from_secs(5);
const AGAIN: Duration = Duration::from_millis(100);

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
    /// The same for someone who did before, and Astral doesn't know it any more.
    RanOut,
    /// Nobody signed in for ten minutes.
    Nobody,
    TurnedDown,
    NoAstral,
}

impl fmt::Display for NotOn {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::SignedOut => "You aren't signed in",
            Self::RanOut => "Your sign-in has run out",
            Self::Nobody => "Nobody signed in",
            Self::TurnedDown => "Signing in didn't work",
            Self::NoAstral => "Astral can't be reached",
        })
    }
}

/// Whoever is signing in, at a terminal or a screen.
pub trait Guest: Send + Sync {
    /// Whether they may be asked to sign in.
    fn is_there(&self) -> bool {
        true
    }
    /// This page is open in their browser.
    fn browser(&self, page: &str);
    /// What they want to be called, or None for the suggested name. `why` is what was
    /// wrong with the last one.
    fn name(
        &self,
        suggested: Option<&str>,
        why: Option<&str>,
    ) -> impl Future<Output = Result<Option<String>>> + Send;
}

impl Cup {
    /// Turns `cup` on, signing in first when that's needed. Says how it went.
    pub async fn on(&self) -> Result<String> {
        let On { name, how } =
            self.on_with(&Typed(self), None).await.map_err(|error| {
                match error.downcast_ref::<NotOn>() {
                    Some(not @ (NotOn::Nobody | NotOn::TurnedDown)) => {
                        anyhow!("{not}. Type cup on to try again.")
                    }
                    _ => error,
                }
            })?;
        if matches!(how, How::Already | How::Trying) {
            self.stays().await?;
        }
        Ok(match how {
            How::New => format!("Welcome to Bombers, {name}!"),
            How::Back => format!("Welcome back, {name}!"),
            How::Already => format!("You're already connected, {name}."),
            How::Trying => format!("Astral can't be reached right now, {name}. Still trying."),
        })
    }

    /// Whoever types `cup on` means for it to stay on, also when Bombers turned it on.
    async fn stays(&self) -> Result<()> {
        let on = self.asks(Ask::Who).await?;
        if matches!(on, Some(Answer::On { with: Some(_), .. })) {
            self.asks(Ask::LetGo).await?;
        }
        Ok(())
    }

    pub(crate) async fn on_with(&self, guest: &impl Guest, with: Option<u32>) -> Result<On> {
        if let Some(on) = self.already().await? {
            return Ok(on);
        }
        if self.home.is_alone() {
            bail!(NotOn::NoAstral);
        }
        let with = with.map(Beside::open).transpose()?;
        let with = with.as_ref();
        let key = self.keys(|keys| keys.load()).await?;
        if let Some(key) = &key
            && let Some(on) = self.begin(key, How::Back, with).await?
        {
            return Ok(on);
        }
        if !guest.is_there() {
            bail!(key.map_or(NotOn::SignedOut, |_| NotOn::RanOut));
        }
        let (key, new) = self.sign_in(guest).await?;
        let save = key.clone();
        self.keys(move |keys| keys.save(&save)).await?;
        let how = if new { How::New } else { How::Back };
        let on = self.begin(&key, how, with).await?;
        on.context("Astral didn't accept the sign-in it just gave")
    }

    async fn already(&self) -> Result<Option<On>> {
        let Some(Answer::On {
            name, connected, ..
        }) = self.asks(Ask::Who).await?
        else {
            return Ok(None);
        };
        let how = if connected { How::Already } else { How::Trying };
        Ok(Some(On { name, how }))
    }

    /// None when Astral doesn't accept the key.
    async fn begin(&self, key: &str, how: How, with: Option<&Beside>) -> Result<Option<On>> {
        let give_up = Instant::now() + LONGEST_GOODBYE;
        loop {
            return match self.start(key, with).await? {
                Began::On { name } => Ok(Some(On { name, how })),
                Began::Already => match self.already().await? {
                    Some(on) => Ok(Some(on)),
                    // One that is just going off, or on.
                    None if Instant::now() < give_up => {
                        sleep(AGAIN).await;
                        continue;
                    }
                    None => bail!("cup is being turned on already"),
                },
                Began::Refused => Ok(None),
                Began::Away { why } => Err(anyhow!(why).context(NotOn::NoAstral)),
                Began::Failed { why } => bail!("{why}"),
            };
        }
    }

    async fn start(&self, key: &str, with: Option<&Beside>) -> Result<Began> {
        match &self.stays {
            Stays::Behind(program) => start(program, &self.home, key, with).await,
            Stays::Within(house) => Ok(house.begin().await),
            Stays::There => match self.asks(Ask::On).await? {
                Some(Answer::Began(began)) => Ok(began),
                Some(other) => bail!("Bombers answered something odd: {other:?}"),
                None => bail!("Bombers isn't open. This goes on with it."),
            },
        }
    }

    /// None while it's off.
    pub(crate) async fn asks(&self, what: Ask) -> Result<Option<Answer>> {
        match &self.stays {
            Stays::Within(house) => Ok(house.answer(what).await),
            _ => ask(&self.home, &what).await,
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
