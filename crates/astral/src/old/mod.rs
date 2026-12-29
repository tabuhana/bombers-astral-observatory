//! Brings accounts, friends and messages over from today's server, again and again until
//! nobody writes there any more. Nothing is ever written to it. On the VPS as root, apart
//! from the Astral that everybody reaches.

mod came;
mod chats;
mod people;
mod pictures;
mod said;

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, ensure};
use bucket::Bucket;
use rusqlite::Transaction;

pub use came::Came;
#[cfg(unix)]
pub use came::{keep_hearing, say};
pub use said::{Old, OldMessage, OldPair, OldPerson, OldPicture, OldRead, State};

use crate::seal::Seal;
use crate::store::Store;

const AT_ONCE: usize = 100;
/// More of them missing than this, and than a tenth, is a mistake and not people leaving.
const MAY_LEAVE: i64 = 3;

/// Where everything goes.
pub struct Copy<'a> {
    pub store: &'a Store,
    pub seal: &'a Arc<Seal>,
    /// None only looks: pictures are opened, and go nowhere.
    pub bucket: Option<&'a Bucket>,
    /// Where today's server has its pictures.
    pub folder: &'a Path,
}

/// What a run did. Only numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Numbers {
    pub new_people: u64,
    pub known_people: u64,
    pub without_discord: u64,
    pub banned: u64,
    pub left: u64,
    pub friends: u64,
    pub requests: u64,
    pub blocks: u64,
    pub undone: u64,
    pub messages: u64,
    pub changed: u64,
    pub deleted: u64,
    pub pictures: u64,
    pub lost_pictures: u64,
    pub invites: u64,
}

/// Nothing at all when there was nothing new.
impl fmt::Display for Numbers {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (number, what) in [
            (self.new_people, "new accounts"),
            (self.without_discord, "of them without Discord"),
            (self.banned, "of them banned on the old server"),
            (self.known_people, "accounts that were on Astral already"),
            (self.left, "accounts that are gone from the old server"),
            (self.friends, "friendships"),
            (self.requests, "friend requests"),
            (self.blocks, "blocks"),
            (
                self.undone,
                "friendships, requests and blocks that are over",
            ),
            (self.messages, "new messages"),
            (self.changed, "changed messages"),
            (self.deleted, "deleted messages"),
            (self.pictures, "pictures"),
            (
                self.lost_pictures,
                "pictures that aren't there or don't open",
            ),
            (self.invites, "invites to games, which stay where they are"),
        ] {
            if number > 0 {
                writeln!(out, "{number:>8}  {what}")?;
            }
        }
        Ok(())
    }
}

/// How far the last run got.
#[derive(Clone, Copy)]
pub struct Before {
    pub upto: i64,
    /// Whether everything was brought once.
    pub whole: bool,
}

/// Each step counts at once. One that breaks off goes on where it was, the next time.
pub async fn bring(copy: &Copy<'_>, old: Old) -> Result<(Numbers, Vec<Came>)> {
    let before = copy.store.old_before().await?;
    ensure!(!old.people.is_empty(), "there is nobody on the old server");
    ensure!(
        old.counter >= before.upto,
        "the old server is behind where it was"
    );
    let mut went = Went::default();
    went.numbers.invites = old.invites;

    let people = Arc::new(old.people);
    let pairs = old.pairs;
    let store = copy.store;
    let accounts = store.old_people(people.clone(), pairs).await?;
    went.add(accounts);
    pictures::on_profiles(copy, &people, &mut went).await?;

    let mut messages = old.messages.into_iter().peekable();
    while messages.peek().is_some() {
        let some: Vec<_> = messages.by_ref().take(AT_ONCE).collect();
        let pictures = pictures::in_messages(copy, &some, &mut went).await?;
        let seal = copy.seal.clone();
        let some = store.old_messages(seal, some, pictures, before.whole);
        went.add(some.await?);
    }
    went.add(store.old_reads(old.reads, old.upto).await?);
    Ok((went.numbers, went.came))
}

/// What one step did.
#[derive(Default)]
struct Went {
    numbers: Numbers,
    came: Vec<Came>,
}

impl Went {
    fn add(&mut self, more: Self) {
        let (all, new) = (&mut self.numbers, more.numbers);
        for (all, new) in [
            (&mut all.new_people, new.new_people),
            (&mut all.known_people, new.known_people),
            (&mut all.without_discord, new.without_discord),
            (&mut all.banned, new.banned),
            (&mut all.left, new.left),
            (&mut all.friends, new.friends),
            (&mut all.requests, new.requests),
            (&mut all.blocks, new.blocks),
            (&mut all.undone, new.undone),
            (&mut all.messages, new.messages),
            (&mut all.changed, new.changed),
            (&mut all.deleted, new.deleted),
            (&mut all.pictures, new.pictures),
        ] {
            *all += new;
        }
        self.came.extend(more.came);
    }
}

fn got_to(turn: &Transaction, upto: i64) -> Result<()> {
    turn.execute("UPDATE old_server SET upto = max(upto, ?1)", [upto])?;
    Ok(())
}

impl Store {
    pub async fn old_before(&self) -> Result<Before> {
        self.with(|db| {
            let before = "SELECT upto, whole FROM old_server";
            Ok(db.query_row(before, [], |row| {
                Ok(Before {
                    upto: row.get(0)?,
                    whole: row.get(1)?,
                })
            })?)
        })
        .await
    }

    /// A copy of everything, to try something on.
    pub async fn copied_to(&self, file: &Path) -> Result<()> {
        let file = file.to_string_lossy().into_owned();
        self.with(move |db| {
            db.execute("VACUUM INTO ?1", [file])?;
            Ok(())
        })
        .await
    }
}
