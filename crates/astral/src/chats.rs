//! What two friends write to each other, on disk. Every refusal that could say whether
//! someone or something is there reads the same.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use shared::{
    Called, Chat, Do, LONGEST_MESSAGE, MOST_EMOJI, MOST_PINS, MOST_REACTIONS, Match, Message, Near,
    Page, Reaction, Status, With, good_emoji, picture_type, safe_name,
};
use ulid::Ulid;

use crate::call::Ended;
use crate::friends::{are_friends, blocks};
use crate::message_files::{Along, put_in, waits};
use crate::seal::Seal;
use crate::space::{no_room, space};
use crate::store::{Store, whole};

const LONGEST_MARK: usize = 64;
/// How many are opened in one go while searching, so nobody else waits long.
const HANDFUL: usize = 500;
const FOUND: usize = 50;

const NOT_THERE: &str = "That isn't there.";
const DELETED: &str = "That message is deleted.";

const VOICE: &str = "voice";
const VIDEO: &str = "video";

const SAY: &str = "UPDATE messages SET sealed = ?3, edited = 1 WHERE chat = ?1 AND at = ?2";

pub const COLUMNS: &str = "messages.chat, at, writer, mark, changed, sealed, reactions, reply,
    edited, pinned, call, lasted, known";

/// What a message says. The only form it has on disk is encrypted.
#[derive(Serialize, Deserialize)]
pub struct Said {
    pub words: String,
    /// What the file in it is called.
    #[serde(default)]
    pub file: Option<String>,
}

/// Who reacted with what, in the order it came.
pub(crate) type Reactions = Vec<(String, Vec<String>)>;

/// How a change went, or why not in words to show.
pub type Went = Result<Changed, String>;

/// What came of it. Nobody hears anything of what was so already.
#[derive(Default)]
pub struct Changed {
    pub message: Option<Message>,
    /// Whether the chat looks different now to whoever did it, and to their friend.
    pub mine: bool,
    pub theirs: bool,
}

pub struct Kept {
    pub chat: i64,
    pub at: u64,
    pub writer: String,
    mark: String,
    changed: u64,
    sealed: Option<Vec<u8>>,
    reactions: Option<Vec<u8>>,
    reply: Option<u64>,
    pub edited: bool,
    pub pinned: bool,
    pub call: Option<Called>,
}

impl Kept {
    pub fn read(row: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            chat: row.get(0)?,
            at: whole(row, 1)?,
            writer: row.get(2)?,
            mark: row.get(3)?,
            changed: whole(row, 4)?,
            sealed: row.get(5)?,
            reactions: row.get(6)?,
            reply: row.get::<_, Option<i64>>(7)?.map(|at| at.max(0) as u64),
            edited: row.get(8)?,
            pinned: row.get(9)?,
            call: called(row.get(10)?, row.get(11)?, row.get(12)?),
        })
    }

    /// None when it's deleted.
    pub fn said(&self, seal: &Seal) -> Result<Option<Said>> {
        let Some(sealed) = &self.sealed else {
            return Ok(None);
        };
        let place = place("words", self.chat, self.at, &self.writer);
        Ok(Some(read(&seal.open(&place, sealed)?)?))
    }

    pub(crate) fn reactions(&self, seal: &Seal) -> Result<Reactions> {
        let Some(sealed) = &self.reactions else {
            return Ok(Vec::new());
        };
        let place = place("reactions", self.chat, self.at, &self.writer);
        read(&seal.open(&place, sealed)?)
    }

    fn told_to(self, me: &str, db: &Connection, seal: &Seal) -> Result<Message> {
        Ok(as_told_to(me, self.message(db, seal)?))
    }

    fn message(self, db: &Connection, seal: &Seal) -> Result<Message> {
        let answers = self.reply.map(|at| find(db, self.chat, at)).transpose()?;
        let reply = match answers.flatten() {
            Some(mut to) => {
                to.reply = None;
                Some(to.message(db, seal)?.as_reply())
            }
            None => None,
        };
        let reactions = self.reactions(seal)?;
        let there = Along::find(db, self.chat, self.at)?;
        let (words, name) = match self.said(seal)? {
            Some(said) => (Some(said.words), said.file),
            None => (None, None),
        };
        Ok(Message {
            at: self.at,
            words,
            picture: there.as_ref().and_then(Along::picture),
            file: there.and_then(|there| there.attached(name)),
            // Like the words, it's gone when it was deleted.
            call: self.sealed.as_ref().and(self.call),
            by: self.writer,
            mark: self.mark,
            changed: self.changed,
            edited: self.edited,
            pinned: self.pinned,
            reply,
            reactions: reactions
                .into_iter()
                .map(|(emoji, by)| Reaction { emoji, by })
                .collect(),
        })
    }
}

/// Whoever called never hears that the other one said no.
pub fn as_told_to(me: &str, mut message: Message) -> Message {
    if message.by == me
        && let Some(call) = &mut message.call
    {
        call.refused = false;
    }
    if let Some(reply) = &mut message.reply
        && reply.by == me
        && let Some(call) = &mut reply.call
    {
        call.refused = false;
    }
    message
}

fn called(call: Option<String>, lasted: Option<i64>, known: bool) -> Option<Called> {
    call.map(|call| Called {
        refused: known && lasted.is_none(),
        video: call == VIDEO,
        lasted: lasted.map(|lasted| lasted.max(0) as u64),
    })
}

// The reason could have some of the words in it, and goes in the log.
fn read<T: DeserializeOwned>(opened: &[u8]) -> Result<T> {
    serde_json::from_slice(opened).map_err(|_| anyhow!("a message isn't what it was"))
}

fn place(what: &str, chat: i64, at: u64, writer: &str) -> String {
    format!("{what} {chat} {at} {writer}")
}

fn pair(one: &str, other: &str) -> String {
    match one < other {
        true => format!("{one} {other}"),
        false => format!("{other} {one}"),
    }
}

pub fn chat_of(db: &Connection, one: &str, other: &str) -> Result<Option<i64>> {
    let chat = "SELECT id FROM chats WHERE pair = ?1";
    let mut chat = db.prepare_cached(chat)?;
    let chat = chat.query_row([pair(one, other)], |row| row.get(0));
    Ok(chat.optional()?)
}

/// Whoever isn't a friend any more leaves a chat to read, but not to someone who blocked
/// them. The other one isn't told of the block: to them it's like being removed.
pub fn may_read(db: &Connection, me: &str, other: &str) -> Result<bool> {
    Ok(are_friends(db, me, other)?
        || (chat_of(db, me, other)?.is_some() && !blocks(db, me, other)?))
}

pub fn find(db: &Connection, chat: i64, at: u64) -> Result<Option<Kept>> {
    let find = format!("SELECT {COLUMNS} FROM messages WHERE chat = ?1 AND at = ?2");
    let mut find = db.prepare_cached(&find)?;
    Ok(find
        .query_row(params![chat, at as i64], Kept::read)
        .optional()?)
}

/// The words as they're kept, or what's wrong with them. A picture or a file needs
/// none.
fn good_words(typed: &str, alone: bool) -> Result<String, String> {
    let words = typed.replace('\0', "");
    let words = words.trim();
    if words.is_empty() && !alone {
        return Err("There's nothing in it.".to_string());
    }
    let long = words.chars().count();
    if long > LONGEST_MESSAGE {
        return Err(format!(
            "That's too long: {long} characters, and {LONGEST_MESSAGE} fit."
        ));
    }
    Ok(words.to_string())
}

/// None when they aren't friends any more.
pub fn write_call(turn: &Transaction, seal: &Seal, ended: &Ended) -> Result<Option<Message>> {
    if !are_friends(turn, &ended.by, &ended.to)? {
        return Ok(None);
    }
    let me = &ended.by;
    let turn = Turn { db: turn, seal, me };
    Ok(Some(turn.called(ended)?))
}

/// One change to one chat, all of it or nothing.
pub(crate) struct Turn<'a> {
    pub db: &'a Transaction<'a>,
    pub seal: &'a Seal,
    pub me: &'a str,
}

impl Turn<'_> {
    fn write(
        &self,
        friend: &str,
        (mark, words): (&str, &str),
        reply: Option<u64>,
        with: Option<&With>,
    ) -> Result<Went> {
        if mark.is_empty() || mark.len() > LONGEST_MARK {
            return no(NOT_THERE);
        }
        let words = match good_words(words, with.is_some()) {
            Ok(words) => words,
            Err(why) => return Ok(Err(why)),
        };
        if !are_friends(self.db, self.me, friend)? {
            return no("You can't write to them.");
        }
        let chat = self.open(friend)?;
        let sent =
            format!("SELECT {COLUMNS} FROM messages WHERE writer = ?1 AND chat = ?2 AND mark = ?3");
        let sent = self
            .db
            .query_row(&sent, params![self.me, chat, mark], Kept::read);
        if let Some(sent) = sent.optional()? {
            return self.went(sent);
        }
        if let Some(at) = reply
            && find(self.db, chat, at)?.is_none()
        {
            return no("What you're answering isn't there any more.");
        }
        if let Some(with) = with
            && !waits(self.db, self.me, &with.version)?
        {
            return no("What goes with it isn't there any more. Try again.");
        }
        let file = with.filter(|with| picture_type(&with.version).is_none());
        let file = file.map(|with| safe_name(&with.name));
        let at = self.next_at(chat)?;
        let sealed = self.sealed(chat, at, self.me, Said { words, file })?;
        if let Some(why) = no_room(&space(self.db, self.me)?, 0, sealed.len() as u64) {
            return Ok(Err(why));
        }
        let changed = self.changes(chat)?;
        self.db.execute(
            "INSERT INTO messages (chat, at, writer, mark, changed, sealed, reply)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                chat,
                at as i64,
                self.me,
                mark,
                changed as i64,
                sealed,
                reply.map(|at| at as i64)
            ],
        )?;
        if let Some(with) = with {
            put_in(self.db, chat, at, &with.version)?;
        }
        self.read(chat, at)?;
        self.again(chat, at)
    }

    /// What is left of a call. Whoever rang hasn't read anything by that.
    fn called(&self, ended: &Ended) -> Result<Message> {
        let chat = self.open(&ended.to)?;
        let at = self.next_at(chat)?;
        let nothing = Said {
            words: String::new(),
            file: None,
        };
        self.db.execute(
            "INSERT INTO messages (chat, at, writer, mark, changed, sealed, call, lasted, known)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                chat,
                at as i64,
                self.me,
                Ulid::generate().to_string(),
                self.changes(chat)? as i64,
                self.sealed(chat, at, self.me, nothing)?,
                if ended.video { VIDEO } else { VOICE },
                ended.lasted,
                ended.known
            ],
        )?;
        let kept = find(self.db, chat, at)?.context("a call is gone")?;
        kept.message(self.db, self.seal)
    }

    /// No two in a chat have the same.
    fn next_at(&self, chat: i64) -> Result<u64> {
        let newest = "SELECT coalesce(max(at), 0) FROM messages WHERE chat = ?1";
        let newest = self.db.query_row(newest, [chat], |row| whole(row, 0))?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
        Ok(now.max(newest + 1))
    }

    fn edit(&self, friend: &str, at: u64, words: &str) -> Result<Went> {
        let kept = match self.theirs_too(friend, at)? {
            Ok(kept) if kept.writer == self.me => kept,
            Ok(_) => return no("Only whoever wrote it can change it."),
            Err(why) => return Ok(Err(why)),
        };
        if kept.call.is_some() {
            return no("There's nothing in a call to change.");
        }
        let there = Along::find(self.db, kept.chat, at)?;
        let words = match good_words(words, there.is_some()) {
            Ok(words) => words,
            Err(why) => return Ok(Err(why)),
        };
        let Some(said) = kept.said(self.seal)? else {
            return no(DELETED);
        };
        if said.words == words {
            return same();
        }
        let said = Said { words, ..said };
        let sealed = self.sealed(kept.chat, at, self.me, said)?;
        let now = kept.sealed.as_ref().map_or(0, Vec::len) as u64;
        if let Some(why) = no_room(&space(self.db, self.me)?, now, sealed.len() as u64) {
            return Ok(Err(why));
        }
        self.db
            .execute(SAY, params![kept.chat, at as i64, sealed])?;
        self.touched(kept.chat, at)
    }

    /// An edit that was made somewhere else.
    pub fn say(&self, kept: &Kept, said: Said) -> Result<()> {
        let sealed = self.sealed(kept.chat, kept.at, &kept.writer, said)?;
        self.db
            .execute(SAY, params![kept.chat, kept.at as i64, sealed])?;
        Ok(())
    }

    /// Taking back your own words never needs a friendship.
    pub fn delete(&self, friend: &str, at: u64) -> Result<Went> {
        let kept = match chat_of(self.db, self.me, friend)? {
            Some(chat) => find(self.db, chat, at)?,
            None => None,
        };
        let Some(kept) = kept.filter(|kept| kept.writer == self.me) else {
            return no(NOT_THERE);
        };
        if kept.sealed.is_none() {
            return same();
        }
        self.db.execute(
            "UPDATE messages
             SET sealed = NULL, reactions = NULL, reply = NULL, edited = 0, pinned = 0
             WHERE chat = ?1 AND at = ?2",
            params![kept.chat, at as i64],
        )?;
        let with = "DELETE FROM message_files WHERE chat = ?1 AND at = ?2";
        self.db.execute(with, params![kept.chat, at as i64])?;
        self.touched(kept.chat, at)
    }

    fn react(&self, friend: &str, at: u64, emoji: &str, on: bool) -> Result<Went> {
        let Some(emoji) = good_emoji(emoji) else {
            return no("That isn't an emoji.");
        };
        let kept = match self.theirs_too(friend, at)? {
            Ok(kept) => kept,
            Err(why) => return Ok(Err(why)),
        };
        let mut reactions = kept.reactions(self.seal)?;
        let here = reactions.iter().position(|(one, _)| one == emoji);
        let mine = here.and_then(|here| reactions[here].1.iter().position(|one| one == self.me));
        match (on, here, mine) {
            (true, _, Some(_)) | (false, _, None) => return same(),
            (true, _, None) => {
                let all: usize = reactions.iter().map(|(_, by)| by.len()).sum();
                if all >= MOST_REACTIONS || (here.is_none() && reactions.len() >= MOST_EMOJI) {
                    return no("There are too many reactions on it already.");
                }
                match here {
                    Some(here) => reactions[here].1.push(self.me.to_string()),
                    None => reactions.push((emoji.to_string(), vec![self.me.to_string()])),
                }
            }
            (false, here, Some(mine)) => {
                let here = here.context("a reaction without an emoji")?;
                reactions[here].1.remove(mine);
                reactions.retain(|(_, by)| !by.is_empty());
            }
        }
        self.put_reactions(&kept, &reactions)?;
        self.touched(kept.chat, at)
    }

    pub fn put_reactions(&self, kept: &Kept, reactions: &Reactions) -> Result<()> {
        let place = place("reactions", kept.chat, kept.at, &kept.writer);
        let sealed = match reactions.is_empty() {
            true => None,
            false => Some(self.seal.seal(&place, &serde_json::to_vec(reactions)?)?),
        };
        self.db.execute(
            "UPDATE messages SET reactions = ?3 WHERE chat = ?1 AND at = ?2",
            params![kept.chat, kept.at as i64, sealed],
        )?;
        Ok(())
    }

    fn pin(&self, friend: &str, at: u64, on: bool) -> Result<Went> {
        let kept = match self.theirs_too(friend, at)? {
            Ok(kept) => kept,
            Err(why) => return Ok(Err(why)),
        };
        if kept.pinned == on {
            return same();
        }
        let many = "SELECT count(*) FROM messages WHERE chat = ?1 AND pinned";
        let many = self.db.query_row(many, [kept.chat], |row| whole(row, 0))?;
        if on && many >= MOST_PINS as u64 {
            return Ok(Err(format!("There are {MOST_PINS} pins here already.")));
        }
        self.put_pin(&kept, on)?;
        self.touched(kept.chat, at)
    }

    pub fn put_pin(&self, kept: &Kept, on: bool) -> Result<()> {
        self.db.execute(
            "UPDATE messages SET pinned = ?3 WHERE chat = ?1 AND at = ?2",
            params![kept.chat, kept.at as i64, on],
        )?;
        Ok(())
    }

    fn reads(&self, friend: &str, at: u64) -> Result<Went> {
        let kept = match are_friends(self.db, self.me, friend)? {
            true => chat_of(self.db, self.me, friend)?,
            false => None,
        };
        let kept = kept.map(|chat| find(self.db, chat, at)).transpose()?;
        let Some(kept) = kept.flatten() else {
            return no(NOT_THERE);
        };
        let (mine, theirs) = self.read(kept.chat, at)?;
        let message = None;
        Ok(Ok(Changed {
            message,
            mine,
            theirs,
        }))
    }

    /// How far they have read only ever moves on. Someone hidden isn't given away by it.
    /// Says whether it did, and whether the friend can see that.
    fn read(&self, chat: i64, at: u64) -> Result<(bool, bool)> {
        let read = self.db.execute(
            "UPDATE in_chat SET read = ?3 WHERE person = ?1 AND chat = ?2 AND read < ?3",
            params![self.me, chat, at as i64],
        )?;
        let shown = self.db.execute(
            "UPDATE in_chat SET shown = read WHERE person = ?1 AND chat = ?2 AND shown < read
             AND (SELECT status FROM people WHERE id = ?1) <> ?3",
            params![self.me, chat, Status::Offline.word()],
        )?;
        Ok((read > 0, shown > 0))
    }

    /// A message of a friend's chat that is there and not deleted.
    fn theirs_too(&self, friend: &str, at: u64) -> Result<Result<Kept, String>> {
        let chat = match are_friends(self.db, self.me, friend)? {
            true => chat_of(self.db, self.me, friend)?,
            false => None,
        };
        let kept = chat.map(|chat| find(self.db, chat, at)).transpose()?;
        Ok(match kept.flatten() {
            None => Err(NOT_THERE.to_string()),
            Some(kept) if kept.sealed.is_none() => Err(DELETED.to_string()),
            Some(kept) => Ok(kept),
        })
    }

    pub fn open(&self, friend: &str) -> Result<i64> {
        if let Some(chat) = chat_of(self.db, self.me, friend)? {
            return Ok(chat);
        }
        let make = "INSERT INTO chats (pair) VALUES (?1) RETURNING id";
        let pair = pair(self.me, friend);
        let chat: i64 = self.db.query_row(make, [pair], |row| row.get(0))?;
        for person in [self.me, friend] {
            let sits = "INSERT INTO in_chat (person, chat) VALUES (?1, ?2)";
            self.db.execute(sits, params![person, chat])?;
        }
        Ok(chat)
    }

    pub fn sealed(&self, chat: i64, at: u64, writer: &str, said: Said) -> Result<Vec<u8>> {
        let said = serde_json::to_vec(&said)?;
        self.seal.seal(&place("words", chat, at, writer), &said)
    }

    pub fn changes(&self, chat: i64) -> Result<u64> {
        let next = "UPDATE chats SET changed = changed + 1 WHERE id = ?1 RETURNING changed";
        Ok(self.db.query_row(next, [chat], |row| whole(row, 0))?)
    }

    fn touched(&self, chat: i64, at: u64) -> Result<Went> {
        self.touch(chat, at)?;
        self.again(chat, at)
    }

    pub fn touch(&self, chat: i64, at: u64) -> Result<()> {
        let changed = self.changes(chat)?;
        self.db.execute(
            "UPDATE messages SET changed = ?3 WHERE chat = ?1 AND at = ?2",
            params![chat, at as i64, changed as i64],
        )?;
        Ok(())
    }

    fn again(&self, chat: i64, at: u64) -> Result<Went> {
        self.went(find(self.db, chat, at)?.context("a message is gone")?)
    }

    fn went(&self, kept: Kept) -> Result<Went> {
        Ok(Ok(Changed {
            message: Some(kept.message(self.db, self.seal)?),
            mine: true,
            theirs: true,
        }))
    }
}

fn no(why: &str) -> Result<Went> {
    Ok(Err(why.to_string()))
}

fn same() -> Result<Went> {
    Ok(Ok(Changed::default()))
}

fn change(db: &mut Connection, seal: &Seal, me: &str, what: &Do) -> Result<Went> {
    let db = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let turn = Turn { db: &db, seal, me };
    let went = match what {
        Do::Write {
            friend,
            mark,
            words,
            reply,
            with,
            file: _,
        } => turn.write(friend, (mark, words), *reply, with.as_ref()),
        Do::Edit { friend, at, words } => turn.edit(friend, *at, words),
        Do::Delete { friend, at } => turn.delete(friend, *at),
        Do::React {
            friend,
            at,
            emoji,
            on,
        } => turn.react(friend, *at, emoji, *on),
        Do::Pin { friend, at, on } => turn.pin(friend, *at, *on),
        Do::Read { friend, at } => turn.reads(friend, *at),
        Do::Writing { .. } | Do::Again { .. } | Do::Forget { .. } => no(NOT_THERE),
    }?;
    if went.is_ok() {
        db.commit()?;
    }
    Ok(went)
}

impl Store {
    pub(crate) async fn chat(&self, seal: Arc<Seal>, me: String, what: Do) -> Result<Went> {
        self.with(move |db| {
            let went = change(db, &seal, &me, &what)?;
            // The old words are in the newest changes as well, until those are put away.
            if matches!(what, Do::Edit { .. } | Do::Delete { .. }) {
                db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
            }
            Ok(went)
        })
        .await
    }

    /// One message as it is now, if they have it.
    pub(crate) async fn message(
        &self,
        seal: Arc<Seal>,
        (one, other): (String, String),
        at: u64,
    ) -> Result<Option<Message>> {
        self.with(move |db| {
            let db = db.transaction()?;
            let Some(chat) = chat_of(&db, &one, &other)? else {
                return Ok(None);
            };
            let kept = find(&db, chat, at)?;
            kept.map(|kept| kept.message(&db, &seal)).transpose()
        })
        .await
    }

    /// Checks that this key is the one everything here was encrypted with.
    pub async fn takes_key(&self, seal: &Arc<Seal>) -> Result<()> {
        let seal = seal.clone();
        self.with(move |db| {
            let check = "SELECT sealed FROM key_check";
            let check = db.query_row(check, [], |row| row.get::<_, Vec<u8>>(0));
            match check.optional()? {
                Some(check) => drop(seal.open("check", &check)?),
                None => {
                    let sealed = seal.seal("check", b"messages")?;
                    db.execute("INSERT INTO key_check VALUES (1, ?1)", [sealed])?;
                }
            }
            Ok(())
        })
        .await
    }

    /// Whether someone who writes may be seen to: by a friend, and not while hidden.
    pub(crate) async fn may_show(&self, me: String, friend: String) -> Result<bool> {
        self.with(move |db| {
            let hidden = "SELECT status = ?2 FROM people WHERE id = ?1";
            let of = [me.as_str(), Status::Offline.word()];
            let hidden: bool = db.query_row(hidden, of, |row| row.get(0))?;
            Ok(!hidden && are_friends(db, &me, &friend)?)
        })
        .await
    }

    /// Every chat they may read, or only the one with `friend`.
    pub(crate) async fn chats(
        &self,
        seal: Arc<Seal>,
        me: String,
        friend: Option<String>,
    ) -> Result<Vec<Chat>> {
        self.with(move |db| {
            let db = db.transaction()?;
            let mut rows = db.prepare_cached(
                "SELECT theirs.person, chats.id, chats.changed, mine.read, theirs.shown,
                     (SELECT count(*) FROM messages WHERE chat = chats.id AND at > mine.read
                      AND writer = theirs.person AND sealed IS NOT NULL AND NOT known),
                     iif(friends.friend IS NULL, people.name, NULL)
                 FROM in_chat AS mine
                 JOIN chats ON chats.id = mine.chat
                 JOIN in_chat AS theirs
                     ON theirs.chat = mine.chat AND theirs.person <> mine.person
                 JOIN people ON people.id = theirs.person
                 LEFT JOIN friends
                     ON friends.person = mine.person AND friends.friend = theirs.person
                 WHERE mine.person = ?1 AND (?2 IS NULL OR theirs.person = ?2)
                 AND (friends.friend IS NOT NULL OR NOT EXISTS (
                     SELECT 1 FROM blocks WHERE person = ?1 AND blocked = theirs.person))",
            )?;
            let mut rows = rows.query(params![me, friend])?;
            let mut chats = Vec::new();
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(1)?;
                let some = |at: u64| (at > 0).then_some(at);
                let name: Option<String> = row.get(6)?;
                let new = match name {
                    Some(_) => 0,
                    None => whole(row, 5)? as u32,
                };
                chats.push(Chat {
                    friend: row.get(0)?,
                    name,
                    changed: whole(row, 2)?,
                    read: some(whole(row, 3)?),
                    seen: some(whole(row, 4)?),
                    new,
                    last: last(&db, &seal, id)?.map(|last| as_told_to(&me, last)),
                });
            }
            chats.sort_by_key(|chat| std::cmp::Reverse(chat.last.as_ref().map(|last| last.at)));
            Ok(chats)
        })
        .await
    }

    /// None when they may not read it.
    pub(crate) async fn page(
        &self,
        seal: Arc<Seal>,
        me: String,
        friend: String,
        near: Near,
        many: usize,
    ) -> Result<Option<Page>> {
        self.with(move |db| {
            let db = db.transaction()?;
            if !may_read(&db, &me, &friend)? {
                return Ok(None);
            }
            let empty = Page {
                messages: Vec::new(),
                older: false,
                newer: false,
            };
            let Some(chat) = chat_of(&db, &me, &friend)? else {
                return Ok(Some(empty));
            };
            let older = |before: u64, many: usize| -> Result<Vec<Kept>> {
                let rows = "at < ?2 ORDER BY at DESC LIMIT ?3";
                let mut kept = some(&db, chat, rows, before, many)?;
                kept.reverse();
                Ok(kept)
            };
            let newer =
                |after: u64, many| some(&db, chat, "at > ?2 ORDER BY at LIMIT ?3", after, many);
            let kept = match near {
                Near::Newest => older(i64::MAX as u64, many)?,
                Near::Before(at) => older(at, many)?,
                Near::After(at) => newer(at, many)?,
                Near::Around(at) => {
                    let mut kept = older(at.saturating_add(1), many.div_ceil(2))?;
                    kept.extend(newer(at, many / 2)?);
                    kept
                }
            };
            let (Some(first), Some(last)) = (kept.first(), kept.last()) else {
                return Ok(Some(empty));
            };
            let older = !older(first.at, 1)?.is_empty();
            let newer = !newer(last.at, 1)?.is_empty();
            let messages = kept.into_iter().map(|kept| kept.told_to(&me, &db, &seal));
            Ok(Some(Page {
                messages: messages.collect::<Result<_>>()?,
                older,
                newer,
            }))
        })
        .await
    }

    pub(crate) async fn pins(
        &self,
        seal: Arc<Seal>,
        me: String,
        friend: String,
    ) -> Result<Option<Page>> {
        self.with(move |db| {
            let db = db.transaction()?;
            if !may_read(&db, &me, &friend)? {
                return Ok(None);
            }
            let kept = match chat_of(&db, &me, &friend)? {
                Some(chat) => some(
                    &db,
                    chat,
                    "pinned AND at > ?2 ORDER BY at LIMIT ?3",
                    0,
                    MOST_PINS,
                )?,
                None => Vec::new(),
            };
            let messages = kept.into_iter().map(|kept| kept.told_to(&me, &db, &seal));
            Ok(Some(Page {
                messages: messages.collect::<Result<_>>()?,
                older: false,
                newer: false,
            }))
        })
        .await
    }

    /// The newest first. Opens everything on the way, since what's on disk can't be
    /// searched.
    pub(crate) async fn search(
        &self,
        seal: Arc<Seal>,
        me: String,
        friend: Option<String>,
        words: &str,
        before: Option<u64>,
    ) -> Result<Vec<Match>> {
        let wanted = words.trim().to_lowercase();
        let mut found = Vec::new();
        // Two chats can have a message at the same moment.
        let mut before = (before.map_or(i64::MAX, |at| at as i64), 0);
        if wanted.is_empty() {
            return Ok(found);
        }
        while found.len() < FOUND {
            let (seal, me, friend) = (seal.clone(), me.clone(), friend.clone());
            let wanted = wanted.clone();
            let handful = self.with(move |db| {
                let db = db.transaction()?;
                let mut rows = db.prepare_cached(&format!(
                    "SELECT {COLUMNS}, theirs.person AS friend FROM messages
                     JOIN in_chat AS mine ON mine.chat = messages.chat AND mine.person = ?1
                     JOIN in_chat AS theirs
                         ON theirs.chat = messages.chat AND theirs.person <> ?1
                     WHERE sealed IS NOT NULL AND (at, messages.chat) < (?2, ?3)
                     AND (?4 IS NULL OR theirs.person = ?4)
                     AND (EXISTS (SELECT 1 FROM friends
                          WHERE person = ?1 AND friends.friend = theirs.person)
                      OR NOT EXISTS (SELECT 1 FROM blocks
                          WHERE person = ?1 AND blocked = theirs.person))
                     ORDER BY at DESC, messages.chat DESC LIMIT ?5"
                ))?;
                let of = params![me, before.0, before.1, friend, HANDFUL as i64];
                let kept = rows.query_map(of, |row| Ok((Kept::read(row)?, row.get("friend")?)))?;
                let kept = kept.collect::<rusqlite::Result<Vec<(Kept, String)>>>()?;
                let next = kept.last().map(|(kept, _)| (kept.at as i64, kept.chat));
                let mut found = Vec::new();
                for (kept, friend) in kept {
                    let said = kept.said(&seal)?;
                    if said.is_some_and(|said| said.words.to_lowercase().contains(&wanted)) {
                        let message = kept.told_to(&me, &db, &seal)?;
                        found.push(Match { friend, message });
                    }
                }
                Ok((next, found))
            });
            let (next, more) = handful.await?;
            found.extend(more);
            match next {
                Some(at) => before = at,
                None => break,
            }
        }
        found.truncate(FOUND);
        Ok(found)
    }
}

/// `rows` says which of a chat: ?2 is an `at` and ?3 how many.
fn some(db: &Connection, chat: i64, rows: &str, at: u64, many: usize) -> Result<Vec<Kept>> {
    let some = format!("SELECT {COLUMNS} FROM messages WHERE chat = ?1 AND {rows}");
    let mut some = db.prepare_cached(&some)?;
    let at = i64::try_from(at).unwrap_or(i64::MAX);
    let some = some.query_map(params![chat, at, many as i64], Kept::read)?;
    Ok(some.collect::<rusqlite::Result<_>>()?)
}

fn last(db: &Connection, seal: &Seal, chat: i64) -> Result<Option<Message>> {
    let last = format!(
        "SELECT {COLUMNS} FROM messages WHERE chat = ?1 AND sealed IS NOT NULL
         ORDER BY at DESC LIMIT 1"
    );
    let mut last = db.prepare_cached(&last)?;
    let last = last.query_row([chat], Kept::read).optional()?;
    last.map(|kept| kept.message(db, seal)).transpose()
}
