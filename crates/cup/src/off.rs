use anyhow::Result;

use crate::Cup;
use crate::local::{Answer, Ask, ask};

impl Cup {
    /// Turns `cup` off. The sign-in is kept for next time.
    pub async fn off(&self) -> Result<String> {
        let who = ask(&self.home, &Ask::Who).await?;
        Ok(match (ask(&self.home, &Ask::Off).await?, who) {
            (None, _) => "You're already disconnected.".to_string(),
            (Some(_), Some(Answer::On { name, .. })) => {
                format!("You're disconnected. Goodbye, {name}!")
            }
            (Some(_), _) => "You're disconnected. Goodbye!".to_string(),
        })
    }
}
