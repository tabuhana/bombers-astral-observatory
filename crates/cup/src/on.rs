use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use tokio::task::spawn_blocking;

use crate::local::{Answer, Ask, ask};
use crate::stay::{Began, start};
use crate::{Cup, Keys};

impl Cup {
    /// Turns `cup` on, signing in first when that's needed. Says how it went.
    pub async fn on(&self) -> Result<String> {
        if let Some(Answer::On { name, connected }) = ask(&self.home, &Ask::Who).await? {
            return Ok(match connected {
                true => format!("You're already on, {name}."),
                false => format!(
                    "You're already on, {name}, but Astral can't be reached right now. Still trying."
                ),
            });
        }
        if let Some(key) = self.keys(|keys| keys.load()).await?
            && let Some(said) = self.begin(&key).await?
        {
            return Ok(said);
        }
        let signed_in = self.sign_in().await?;
        let key = signed_in.key.clone();
        self.keys(move |keys| keys.save(&key)).await?;
        let began = self.begin(&signed_in.key).await?;
        began.ok_or_else(|| anyhow!("Astral didn't accept the sign-in it just gave"))
    }

    /// None when Astral doesn't accept the key.
    async fn begin(&self, key: &str) -> Result<Option<String>> {
        match start(self, key).await? {
            Began::On { name } => Ok(Some(format!("You're on, {name}."))),
            Began::Already => Ok(Some("You're already on.".to_string())),
            Began::Refused => Ok(None),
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
