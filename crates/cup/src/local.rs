//! How the commands talk to the `cup` that is on, without leaving this computer.

use std::io::{Error, ErrorKind};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use anyhow::Result;
use interprocess::local_socket::tokio::{Listener, Stream, prelude::*};
use interprocess::local_socket::{ListenerOptions, Name};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use shared::{
    Change, Changed, Decide, Decided, Edit, Edited, Everyone, Found, Friends, Heard, Look, Mine,
    Play, Space, Status, Theirs,
};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
    ReadBuf,
};
use tokio::time::timeout;

use crate::Home;
use crate::astral::Astral;
use crate::talks::Talks;

const LONGEST: u64 = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(5);
// Some answers come from Astral, which is given 10 seconds.
const WAIT_FOR_ASTRAL: Duration = Duration::from_secs(15);
// And pictures two minutes.
const WAIT_FOR_PICTURE: Duration = Duration::from_secs(125);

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
    Space,
    Everyone,
    Decide(Decide),
    /// From here on every line in is a `Play` and every line out a `Heard`, until either
    /// side closes.
    Play,
    /// Puts a file on this computer on your profile.
    Picture {
        what: String,
        file: PathBuf,
    },
    /// Fetches a friend's picture into a file on this computer.
    See {
        friend: String,
        version: String,
        to: PathBuf,
    },
}

impl Ask {
    fn wait(&self) -> Duration {
        match self {
            Self::Picture { .. } | Self::See { .. } => WAIT_FOR_PICTURE,
            _ => WAIT_FOR_ASTRAL,
        }
    }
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
    /// None while Astral has nowhere to keep pictures.
    Picture(Option<Edited>),
    Seen(bool),
    Space(Space),
    /// None when they aren't an admin.
    Everyone(Option<Everyone>),
    /// The same.
    Decided(Option<Decided>),
    Trouble(String),
}

async fn reach(home: &Home) -> Result<Option<Stream>> {
    match Stream::connect(name(home)?).await {
        Ok(talk) => Ok(Some(talk)),
        Err(error) if nobody(&error) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// A program that plays with others. It can say something while it waits to hear.
pub struct Program {
    says: tokio::sync::Mutex<Arc<Stream>>,
    hears: tokio::sync::Mutex<BufReader<Hears>>,
}

struct Hears(Arc<Stream>);

impl AsyncRead for Hears {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut &*self.0).poll_read(context, into)
    }
}

impl Program {
    /// None when `cup` is off.
    pub async fn open(home: &Home) -> Result<Option<Self>> {
        let Some(talk) = reach(home).await? else {
            return Ok(None);
        };
        say(&talk, &Ask::Play).await?;
        let talk = Arc::new(talk);
        Ok(Some(Self {
            hears: BufReader::new(Hears(talk.clone())).into(),
            says: talk.into(),
        }))
    }

    pub async fn say(&self, play: &Play) -> Result<()> {
        say(&*self.says.lock().await, play).await
    }

    /// None when `cup` was turned off. Giving up halfway loses a line, so let it wait.
    pub async fn hear(&self) -> Result<Option<Heard>> {
        let line = read(&mut *self.hears.lock().await).await?;
        Ok(line.map(|line| serde_json::from_str(&line)).transpose()?)
    }
}

/// None when `cup` is off.
pub async fn ask(home: &Home, ask: &Ask) -> Result<Option<Answer>> {
    let Some(talk) = reach(home).await? else {
        return Ok(None);
    };
    timeout(ask.wait(), async {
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
pub async fn answer(
    door: Listener,
    now: &Mutex<Answer>,
    astral: &Astral,
    talks: &Arc<Talks>,
) -> Result<Stream> {
    loop {
        let talk = door.accept().await?;
        let mut asks = BufReader::new(&talk);
        let asked = timeout(WAIT, read(&mut asks)).await;
        // A program may have said more already.
        let early = asks.buffer().to_vec();
        let asked = asked.ok().and_then(Result::ok).flatten();
        match asked.and_then(|line| serde_json::from_str(&line).ok()) {
            Some(Ask::Off) => return Ok(talk),
            Some(Ask::Play) => {
                let talks = talks.clone();
                tokio::spawn(async move { play(&talk, &early, &talks).await });
            }
            Some(Ask::Who) => {
                let now = now.lock().unwrap_or_else(PoisonError::into_inner).clone();
                // Whoever asked may have left already.
                let _ = say(&talk, &now).await;
            }
            // Astral can take a while, and nobody else should wait for that.
            Some(ask) => {
                let astral = astral.clone();
                tokio::spawn(async move {
                    let answer = astral.answer(ask).await;
                    let answer = answer.unwrap_or_else(|why| Answer::Trouble(why.to_string()));
                    let _ = say(&talk, &answer).await;
                });
            }
            None => {}
        }
    }
}

/// Until the program closes, or takes nothing any more.
async fn play(talk: &Stream, early: &[u8], talks: &Talks) {
    let (number, hears) = talks.open();
    let asks = async {
        let mut asks = BufReader::new(early.chain(talk));
        while let Ok(Some(line)) = read(&mut asks).await {
            match serde_json::from_str(&line) {
                Ok(play) => talks.asked(number, play),
                Err(_) => talks.not_understood(number),
            }
        }
    };
    let tells = async {
        while let Some(line) = hears.next().await {
            if write(talk, &line).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        () = asks => {}
        () = tells => {}
    }
    talks.close(number);
}

pub async fn say(talk: &Stream, what: &impl Serialize) -> Result<()> {
    write(talk, &serde_json::to_string(what)?).await
}

async fn write(mut talk: impl AsyncWrite + Unpin, line: &str) -> Result<()> {
    talk.write_all(format!("{line}\n").as_bytes()).await?;
    Ok(talk.flush().await?)
}

/// One line. None when the other side closed.
async fn read(talk: &mut (impl AsyncBufRead + Unpin)) -> Result<Option<String>> {
    let mut line = String::new();
    talk.take(LONGEST).read_line(&mut line).await?;
    Ok(line.ends_with('\n').then_some(line))
}

async fn hear<T: DeserializeOwned>(talk: &Stream) -> Result<Option<T>> {
    let line = read(&mut BufReader::new(talk)).await?;
    Ok(line.map(|line| serde_json::from_str(&line)).transpose()?)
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
