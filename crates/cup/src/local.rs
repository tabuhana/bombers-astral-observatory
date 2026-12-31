//! How the commands talk to the `cup` that is on, without leaving this computer.

use std::io::{Error, ErrorKind};
use std::marker::PhantomData;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use anyhow::Result;
use interprocess::local_socket::tokio::{Listener, Stream, prelude::*};
use interprocess::local_socket::{ListenerOptions, Name};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use shared::{
    Call, CallHeard, Change, Changed, Decide, Decided, Digits, Direct, DirectWith, Do, Edit,
    Edited, Everyone, Found, Friends, Heard, LetIn, Look, LookUp, Match, Mine, News, Outbox, Page,
    PhoneCode, Play, QuickNote, SignedIn, Space, Status, Theirs, Theme, ThemeChange, ThemeChanged,
    Told,
};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
    ReadBuf,
};
use tokio::time::timeout;

use crate::Home;
use crate::stay::Began;
use crate::staying::Staying;

const LONGEST: u64 = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(5);
// Some answers come from Astral, which is given 10 seconds.
const WAIT_FOR_ASTRAL: Duration = Duration::from_secs(15);
// It tries that long, and may wait for whoever has to unlock the password store.
const WAIT_FOR_LINE: Duration = Duration::from_secs(60);
// And pictures two minutes.
const WAIT_FOR_PICTURE: Duration = Duration::from_secs(125);
const WAIT_FOR_FILE: Duration = Duration::from_secs(605);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ask {
    Who,
    Off,
    /// It isn't on yet, and is there: inside Bombers, which goes on with the sign-in that
    /// this computer has.
    On,
    /// It no longer goes off with the program it was turned on for. Answered like `Who`.
    LetGo,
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
    Chat(Do),
    ReadChat(LookUp),
    Direct(Direct),
    /// From here on every line in is a `Play` and every line out a `Heard`, until either
    /// side closes.
    Play,
    /// The same with `Call` and `CallHeard`. Closing it leaves the call.
    Calls,
    /// From here on every line out is a `News`, until either side closes.
    Watch,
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
    /// The same for one in a chat with them, whoever wrote it.
    SeeInChat {
        friend: String,
        version: String,
        to: PathBuf,
    },
    /// Saves a file from a chat in a folder of this computer, under its own name or the
    /// next that is free.
    SaveFromChat {
        friend: String,
        version: String,
        name: String,
        folder: PathBuf,
    },
    /// Everything they are signed in on.
    Devices,
    /// By its id.
    SignOutDevice(String),
    /// One to show, that a phone can scan to sign in. The one before it ends.
    PhoneCode,
    HidePhoneCode,
    PhoneDigits(Digits),
    /// By its key, or `worn`.
    ReadTheme(String),
    /// Into a file on this computer.
    FetchWallpaper {
        mark: String,
        to: PathBuf,
    },
    /// With the files of its pictures.
    ChangeTheme(ThemeChange<PathBuf>),
    /// The next quick note, with its files in this folder. It's for this computer alone
    /// until `GotNote`, or for a while.
    NextNote {
        folder: PathBuf,
    },
    /// It's saved here, so Astral can delete it.
    GotNote(String),
}

impl Ask {
    fn wait(&self) -> Duration {
        match self {
            Self::On => WAIT_FOR_LINE,
            Self::Picture { .. } | Self::See { .. } | Self::SeeInChat { .. } => WAIT_FOR_PICTURE,
            Self::FetchWallpaper { .. } => WAIT_FOR_PICTURE,
            Self::SaveFromChat { .. } | Self::ChangeTheme(_) | Self::NextNote { .. } => {
                WAIT_FOR_FILE
            }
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
        /// The program it goes off with.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        with: Option<u32>,
    },
    Off,
    Began(Began),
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
    /// Where it is now. None when it isn't there any more, or not now.
    Saved(Option<PathBuf>),
    Space(Space),
    /// None when they aren't an admin.
    Everyone(Option<Everyone>),
    /// The same.
    Decided(Option<Decided>),
    /// Why not, in words to show.
    Chatted(Option<String>),
    Page(Page),
    Matches(Vec<Match>),
    /// Everyone there or waited for, after it.
    Direct(Vec<DirectWith>),
    /// This one first.
    Devices(Vec<SignedIn>),
    /// False when it was already.
    SignedOut(bool),
    /// None while Astral has no website.
    PhoneCode(Option<PhoneCode>),
    Phone(LetIn),
    /// None when it isn't there.
    Theme(Option<Theme>),
    /// None while Astral can't keep themes.
    ThemeChanged(Option<ThemeChanged>),
    /// None when nothing waits.
    Note(Option<QuickNote<PathBuf>>),
    /// False when Astral doesn't have it for this computer.
    Got(bool),
    Trouble(String),
}

impl From<Told> for Answer {
    fn from(told: Told) -> Self {
        match told {
            Told::Done => Self::Chatted(None),
            Told::No { why } => Self::Chatted(Some(why)),
            Told::Trouble { why } => Self::Trouble(why),
            Told::Page(page) => Self::Page(page),
            Told::Matches { matches } => Self::Matches(matches),
        }
    }
}

/// Whether there is a door at all.
pub async fn is_there(home: &Home) -> bool {
    !matches!(reach(home).await, Ok(None))
}

async fn reach(home: &Home) -> Result<Option<Stream>> {
    match Stream::connect(name(home)?).await {
        Ok(talk) => Ok(Some(talk)),
        Err(error) if nobody(&error) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// A program that talks with `cup` for as long as it's open. It can say something while
/// it waits to hear.
pub struct Talk<S, H> {
    says: tokio::sync::Mutex<Arc<Stream>>,
    hears: tokio::sync::Mutex<BufReader<Hears>>,
    words: PhantomData<fn(S) -> H>,
}

/// One that plays with others.
pub type Program = Talk<Play, Heard>;
/// One that calls friends.
pub type Phone = Talk<Call, CallHeard>;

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
    /// None when `cup` is off. Inside Bombers the first `hear` says so instead.
    pub async fn open(home: &Home) -> Result<Option<Self>> {
        Self::begin(home, &Ask::Play).await
    }
}

impl Phone {
    /// None when `cup` is off. Inside Bombers the first `hear` says so instead.
    pub async fn open(home: &Home) -> Result<Option<Self>> {
        Self::begin(home, &Ask::Calls).await
    }
}

impl<S: Serialize, H: DeserializeOwned> Talk<S, H> {
    async fn begin(home: &Home, ask: &Ask) -> Result<Option<Self>> {
        let Some(talk) = reach(home).await? else {
            return Ok(None);
        };
        say(&talk, ask).await?;
        let talk = Arc::new(talk);
        Ok(Some(Self {
            hears: BufReader::new(Hears(talk.clone())).into(),
            says: talk.into(),
            words: PhantomData,
        }))
    }

    pub async fn say(&self, what: &S) -> Result<()> {
        say(&*self.says.lock().await, what).await
    }

    /// None when `cup` was turned off. Giving up halfway loses a line, so let it wait.
    pub async fn hear(&self) -> Result<Option<H>> {
        let line = read(&mut *self.hears.lock().await).await?;
        Ok(line.map(|line| serde_json::from_str(&line)).transpose()?)
    }
}

/// A program that shows someone their friends.
pub struct Screen(BufReader<Stream>);

impl Screen {
    /// None when `cup` is off. Inside Bombers the first `hear` says so instead.
    pub async fn open(home: &Home) -> Result<Option<Self>> {
        let Some(talk) = reach(home).await? else {
            return Ok(None);
        };
        say(&talk, &Ask::Watch).await?;
        Ok(Some(Self(BufReader::new(talk))))
    }

    /// None when `cup` was turned off. Giving up halfway loses a line, so let it wait.
    pub async fn hear(&mut self) -> Result<Option<News>> {
        let line = read(&mut self.0).await?;
        Ok(line.map(|line| serde_json::from_str(&line)).transpose()?)
    }
}

/// None when `cup` is off.
pub async fn ask(home: &Home, ask: &Ask) -> Result<Option<Answer>> {
    let Some(talk) = reach(home).await? else {
        return Ok(None);
    };
    let answer = timeout(ask.wait(), async {
        say(&talk, ask).await?;
        hear(&talk).await
    });
    match answer.await? {
        Err(error) if error.downcast_ref().is_some_and(is_gone) => Ok(None),
        answer => answer,
    }
}

/// It went off while it was asked.
fn is_gone(error: &Error) -> bool {
    // What Windows says when the other side let go, which Rust has no word for.
    const PIPE_NOT_CONNECTED: i32 = 233;
    matches!(
        error.kind(),
        ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::NotConnected
    ) || cfg!(windows) && error.raw_os_error() == Some(PIPE_NOT_CONNECTED)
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

/// Someone who came to the door, and what they asked first.
pub struct Caller {
    pub talk: Stream,
    pub ask: Ask,
    /// A program may have said more already.
    early: Vec<u8>,
}

/// Whoever comes next and asks something that is understood.
pub async fn next(door: &Listener) -> Result<Caller> {
    loop {
        let talk = door.accept().await?;
        let mut asks = BufReader::new(&talk);
        let asked = timeout(WAIT, read(&mut asks)).await;
        let early = asks.buffer().to_vec();
        let asked = asked.ok().and_then(Result::ok).flatten();
        if let Some(ask) = asked.and_then(|line| serde_json::from_str(&line).ok()) {
            return Ok(Caller { talk, ask, early });
        }
    }
}

/// A talk that is over once this is dropped, whether or not the other side read all of it.
/// Windows would wait for that, and `interprocess` waits for one at a time: a program that
/// reads nothing would keep all others from hearing that `cup` went off.
struct Open(Stream);

impl Drop for Open {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            let Stream::NamedPipe(talk) = &self.0;
            talk.inner().assume_flushed();
        }
    }
}

/// Until they have their answer, or for as long as they talk.
pub async fn serve(caller: Caller, staying: &Staying) {
    let Caller { talk, ask, early } = caller;
    let programs = &staying.programs;
    match ask {
        Ask::Play => {
            let talk = Open(talk);
            let (number, hears) = programs.talks.open();
            let said = |line: &str| match serde_json::from_str(line) {
                Ok(play) => programs.talks.asked(number, play),
                Err(_) => programs.talks.not_understood(number),
            };
            tokio::select! {
                () = both_ways(&talk.0, &early, &hears, said) => {}
                () = staying.until_gone() => {}
            }
            programs.talks.close(number);
        }
        Ask::Calls => {
            let talk = Open(talk);
            let (number, hears) = programs.calls.open();
            let said = |line: &str| match serde_json::from_str(line) {
                Ok(call) => programs.calls.asked(number, call),
                Err(_) => programs.calls.not_understood(number),
            };
            tokio::select! {
                () = both_ways(&talk.0, &early, &hears, said) => {}
                () = staying.until_gone() => {}
            }
            programs.calls.close(number);
        }
        Ask::Watch => {
            let talk = Open(talk);
            let (number, shows) = programs.screens.open();
            tokio::select! {
                () = closed(&talk.0) => {}
                () = pass_on(&talk.0, &shows) => {}
                () = staying.until_gone() => {}
            }
            programs.screens.close(number);
        }
        // Whoever asked may have left already.
        ask => drop(say(&talk, &staying.answer(ask).await).await),
    }
}

/// Until the program closes, or is closed here.
async fn both_ways<K: PartialEq>(
    talk: &Stream,
    early: &[u8],
    hears: &Outbox<K>,
    said: impl Fn(&str),
) {
    let asks = async {
        let mut asks = BufReader::new(early.chain(talk));
        while let Ok(Some(line)) = read(&mut asks).await {
            said(&line);
        }
    };
    tokio::select! {
        () = asks => {}
        () = pass_on(talk, hears) => {}
    }
}

/// Until it's closed here. A program that closed takes nothing any more, but what it said
/// before that may still have to be read.
async fn pass_on<K: PartialEq>(talk: &Stream, waiting: &Outbox<K>) {
    let mut takes = true;
    while let Some(line) = waiting.next().await {
        takes = takes && write(talk, &line).await.is_ok();
    }
}

async fn closed(talk: &Stream) {
    let mut said = BufReader::new(talk);
    while matches!(read(&mut said).await, Ok(Some(_))) {}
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
    let folder = shared::fingerprint(home.folder.to_string_lossy().as_bytes());
    Ok(format!("cup-{folder}").to_ns_name::<GenericNamespaced>()?)
}

#[cfg(unix)]
fn name(home: &Home) -> Result<Name<'static>> {
    use interprocess::local_socket::GenericFilePath;
    let socket = home.folder.join("cup.sock");
    Ok(socket.to_fs_name::<GenericFilePath>()?)
}
