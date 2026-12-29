//! What today's server says, read from its database without being able to change it.

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;

const READ: &str = include_str!("read.sql");

/// Everything it said in one go. `messages` are only those with something new.
#[derive(Default)]
pub struct Old {
    pub people: Vec<OldPerson>,
    pub pairs: Vec<OldPair>,
    pub reads: Vec<OldRead>,
    pub messages: Vec<OldMessage>,
    /// Invites to a game, which stay where they are.
    pub invites: u64,
    /// The number of the last change to any message that is there.
    pub upto: i64,
    /// The last number it gave out. It never goes back.
    pub counter: i64,
}

#[derive(Deserialize)]
#[serde(tag = "is", rename_all = "kebab-case")]
enum Line {
    Person(OldPerson),
    Pair(OldPair),
    Read(OldRead),
    Message(OldMessage),
    End(End),
}

#[derive(Clone, Default, Deserialize)]
pub struct OldPerson {
    pub id: String,
    pub discord: Option<String>,
    pub name: String,
    pub code: String,
    /// In seconds.
    pub joined: i64,
    pub banned: bool,
    pub birthday: Option<String>,
    pub timezone: Option<String>,
    /// Whether not even friends see their profile.
    pub hidden: bool,
    pub picture: Option<OldPicture>,
    pub banner: Option<OldPicture>,
}

/// When it was put up, and which part of it shows.
#[derive(Clone, Deserialize)]
pub struct OldPicture {
    pub changed: i64,
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}

impl OldPicture {
    pub(super) fn version(&self) -> String {
        format!("{} {} {} {}", self.changed, self.x, self.y, self.scale)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Pending,
    Accepted,
    Blocked,
}

#[derive(Clone, Deserialize)]
pub struct OldPair {
    pub one: String,
    pub other: String,
    pub state: State,
    /// Who asked, or who blocked.
    pub by: String,
    /// In seconds.
    pub since: i64,
}

/// How far `person` has read what `friend` wrote.
#[derive(Clone, Deserialize)]
pub struct OldRead {
    pub person: String,
    pub friend: String,
    pub at: i64,
    /// Missing from the time before that was kept.
    pub id: Option<String>,
}

// No Debug: what a message says must never end up in a log.
#[derive(Clone, Default, Deserialize)]
pub struct OldMessage {
    pub number: i64,
    pub id: String,
    pub from: String,
    pub to: String,
    pub at: i64,
    pub words: String,
    pub edited: Option<i64>,
    pub deleted: bool,
    pub answers: Option<String>,
    pub pinned: bool,
    pub picture: bool,
    /// Each an emoji and who.
    pub reactions: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct End {
    people: usize,
    pairs: usize,
    reads: usize,
    messages: usize,
    invites: u64,
    upto: i64,
    counter: i64,
}

impl Old {
    /// Asks `psql`, which finds the database by its own settings.
    pub fn read(after: i64) -> Result<Self> {
        let mut psql = Command::new("psql")
            .args(["-X", "-q", "-A", "-t", "-v", "ON_ERROR_STOP=1"])
            .args(["-v", &format!("after={after}"), "-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("psql can't be started")?;
        let mut asks = psql.stdin.take().context("psql doesn't listen")?;
        asks.write_all(READ.as_bytes())?;
        drop(asks);
        let answer = psql.wait_with_output()?;
        ensure!(
            answer.status.success(),
            "the old server's data can't be read"
        );
        Self::parse(std::str::from_utf8(&answer.stdout)?)
    }

    /// Anything missing would look as if somebody had taken it away.
    pub fn parse(said: &str) -> Result<Self> {
        let mut old = Self::default();
        let mut end = None;
        for line in said.lines().filter(|line| !line.is_empty()) {
            // The reason could have some of the words in it, and goes in the log.
            let line = serde_json::from_str(line)
                .map_err(|_| anyhow!("the old server said something that can't be read"))?;
            match line {
                Line::Person(person) => old.people.push(person),
                Line::Pair(pair) => old.pairs.push(pair),
                Line::Read(read) => old.reads.push(read),
                Line::Message(message) => old.messages.push(message),
                Line::End(last) => end = Some(last),
            }
        }
        let end = end.context("the old server stopped before the end")?;
        let came = (
            old.people.len(),
            old.pairs.len(),
            old.reads.len(),
            old.messages.len(),
        );
        ensure!(
            came == (end.people, end.pairs, end.reads, end.messages),
            "not everything came from the old server"
        );
        (old.invites, old.upto, old.counter) = (end.invites, end.upto, end.counter);
        Ok(old)
    }
}
