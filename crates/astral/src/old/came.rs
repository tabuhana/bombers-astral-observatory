//! Tells the Astral that everybody reaches what a run changed, so that whoever is here
//! hears of it at once.

#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::sync::Arc;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::app::Astral;

/// Something that is different now, for whoever it's about. It never has any words in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "came", rename_all = "kebab-case")]
pub enum Came {
    /// How somebody looks to their friends.
    Person {
        person: String,
    },
    /// What two people are to each other.
    Pair {
        one: String,
        other: String,
    },
    Message {
        by: String,
        to: String,
        at: u64,
    },
    /// `one` has read more of what `friend` wrote.
    Read {
        one: String,
        friend: String,
    },
}

/// Only root and Astral itself get to where this is.
#[cfg(unix)]
const DOOR: &str = "old.door";
#[cfg(unix)]
const LONGEST: usize = 4096;

/// Hears what a run says, for as long as Astral is on.
#[cfg(unix)]
pub async fn keep_hearing(astral: Arc<Astral>, data: &Path) -> Result<()> {
    let door = data.join(DOOR);
    // From the last time it was on.
    let _ = std::fs::remove_file(&door);
    let door = tokio::net::UnixDatagram::bind(door)?;
    let mut said = [0; LONGEST];
    loop {
        let size = door.recv(&mut said).await?;
        let went = match serde_json::from_slice(&said[..size]) {
            Ok(came) => astral.hears_of(came).await,
            Err(why) => Err(why.into()),
        };
        if let Err(why) = went {
            eprintln!("problem: {why:#}");
        }
    }
}

/// Astral may be off. Then everybody hears it when they are back anyway.
#[cfg(unix)]
pub async fn say(data: &Path, all: &[Came]) -> Result<()> {
    let line = tokio::net::UnixDatagram::unbound()?;
    if line.connect(data.join(DOOR)).is_err() {
        return Ok(());
    }
    for came in all {
        line.send(&serde_json::to_vec(came)?).await?;
    }
    Ok(())
}

impl Astral {
    pub async fn hears_of(&self, came: Came) -> Result<()> {
        // A picture may have gone with it.
        self.pictures.left.notify_one();
        match came {
            Came::Person { person } => self.news.about(&person),
            Came::Pair { one, other } => {
                self.are_different(&one, &other).await?;
                self.tell_chats(&one).await?;
                self.tell_chats(&other).await?;
            }
            Came::Message { by, to, at } => self.tell_of(&by, &to, Some(at)).await?,
            Came::Read { one, friend } => self.tell_of(&one, &friend, None).await?,
        }
        Ok(())
    }
}
