//! How the commands talk to the `cup` that is on, without leaving this computer.

use std::io::{Error, ErrorKind};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use anyhow::Result;
use interprocess::local_socket::tokio::{Listener, Stream, prelude::*};
use interprocess::local_socket::{ListenerOptions, Name};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use shared::{Change, Changed, Edit, Edited, Found, Friends, Look, Mine, Status, Theirs};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::time::timeout;

use crate::Home;
use crate::astral::Astral;

const LONGEST: u64 = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(5);
// Some answers come from Astral, which is given 10 seconds.
const WAIT_FOR_ASTRAL: Duration = Duration::from_secs(15);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ask {
    Who,
    Off,
    Friends,
    Change(Change),
    Status(Status),
    Mine,
    /// A friend, by id.
    View(String),
    Edit(Edit),
    Look(Look),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answer {
    On {
        name: String,
        connected: bool,
    },
    Off,
    Friends(Friends),
    Changed(Changed),
    Status(Status),
    Mine(Mine),
    /// None when they aren't friends.
    Theirs(Option<Theirs>),
    Edited(Edited),
    /// None while Astral has no list of places.
    Found(Option<Vec<Found>>),
    Trouble(String),
}

/// None when `cup` is off.
pub async fn ask(home: &Home, ask: &Ask) -> Result<Option<Answer>> {
    let talk = match Stream::connect(name(home)?).await {
        Ok(talk) => talk,
        Err(error) if nobody(&error) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    timeout(WAIT_FOR_ASTRAL, async {
        say(&talk, ask).await?;
        hear(&talk).await
    })
    .await?
}

fn nobody(error: &Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::ConnectionRefused
    )
}

pub fn open(home: &Home) -> Result<Listener> {
    // Only the one `cup` holding the lock gets here, so what's left there is dead.
    let door = ListenerOptions::new().name(name(home)?).try_overwrite(true);
    Ok(door.create_tokio()?)
}

/// Answers until someone asks for off, and returns whoever is waiting to hear it.
pub async fn answer(door: Listener, now: &Mutex<Answer>, astral: &Astral) -> Result<Stream> {
    loop {
        let talk = door.accept().await?;
        match timeout(WAIT, hear(&talk)).await {
            Ok(Ok(Some(Ask::Off))) => return Ok(talk),
            Ok(Ok(Some(Ask::Who))) => {
                let now = now.lock().unwrap_or_else(PoisonError::into_inner).clone();
                // Whoever asked may have left already.
                let _ = say(&talk, &now).await;
            }
            // Astral can take a while, and nobody else should wait for that.
            Ok(Ok(Some(ask))) => {
                let astral = astral.clone();
                tokio::spawn(async move {
                    let answer = astral.answer(ask).await;
                    let answer = answer.unwrap_or_else(|why| Answer::Trouble(why.to_string()));
                    let _ = say(&talk, &answer).await;
                });
            }
            _ => {}
        }
    }
}

pub async fn say(mut talk: &Stream, what: &impl Serialize) -> Result<()> {
    let mut line = serde_json::to_vec(what)?;
    line.push(b'\n');
    talk.write_all(&line).await?;
    Ok(talk.flush().await?)
}

async fn hear<T: DeserializeOwned>(talk: &Stream) -> Result<Option<T>> {
    let mut line = String::new();
    let mut talk = BufReader::new(talk).take(LONGEST);
    match talk.read_line(&mut line).await? {
        0 => Ok(None),
        _ => Ok(Some(serde_json::from_str(&line)?)),
    }
}

#[cfg(windows)]
fn name(home: &Home) -> Result<Name<'static>> {
    use interprocess::local_socket::GenericNamespaced;
    let folder = shared::fingerprint(&home.folder.to_string_lossy());
    Ok(format!("cup-{folder}").to_ns_name::<GenericNamespaced>()?)
}

#[cfg(unix)]
fn name(home: &Home) -> Result<Name<'static>> {
    use interprocess::local_socket::GenericFilePath;
    let socket = home.folder.join("cup.sock");
    Ok(socket.to_fs_name::<GenericFilePath>()?)
}
