use anyhow::Result;

use crate::Cup;
use crate::local::{Ask, ask};

impl Cup {
    /// Turns `cup` off. The sign-in is kept for next time.
    pub async fn off(&self) -> Result<String> {
        let said = match ask(&self.home, &Ask::Off).await? {
            Some(_) => "You're off.",
            None => "You're already off.",
        };
        Ok(said.to_string())
    }
}
