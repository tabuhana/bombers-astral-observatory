use anyhow::{Result, bail};
use shared::Status;

use crate::Cup;
use crate::local::{Answer, Ask};

impl Cup {
    /// Says what friends see, after changing it when there is something to change.
    pub async fn status(&self, status: Option<Status>) -> Result<String> {
        let Some(status) = status else {
            return Ok(seen(self.friends().await?.status));
        };
        match self.through(Ask::Status(status)).await? {
            Answer::Status(status) => Ok(seen(status)),
            other => bail!("cup answered something odd: {other:?}"),
        }
    }
}

pub(crate) fn seen(status: Status) -> String {
    match status {
        Status::Offline => "You look offline to your friends. You're still connected.".to_string(),
        shown => format!("Your friends see you as {}.", said(shown)),
    }
}

pub(crate) fn said(status: Status) -> &'static str {
    match status {
        Status::Dnd => "do not disturb",
        other => other.word(),
    }
}
