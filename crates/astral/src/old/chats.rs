//! Messages and how far they were read. What the old server says of one is compared with
//! what it said last, so nothing that was done here is undone.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use shared::{MOST_EMOJI, MOST_PINS, MOST_REACTIONS, Status, good_emoji};

use super::people::person;
use super::{Came, Numbers, OldMessage, OldRead, Went, got_to};
use crate::chats::{Kept, Said, Turn, chat_of, find};
use crate::message_files::put_in;
use crate::seal::Seal;
use crate::store::{Store, millis, whole};

/// What the old server said last of a message, apart from its words.
#[derive(Default, PartialEq, Serialize, Deserialize)]
struct Last {
    edited: Option<i64>,
    pinned: bool,
    reactions: Vec<(String, String)>,
}

impl Last {
    fn of(message: &OldMessage) -> Self {
        Self {
            edited: message.edited,
            pinned: message.pinned,
            reactions: message.reactions.clone(),
        }
    }
}

/// Where a message is, and what was said of it last. None once it's deleted here.
struct Known {
    chat: i64,
    at: u64,
    sealed: Option<Vec<u8>>,
}

fn known(turn: &Transaction, id: &str) -> Result<Option<Known>> {
    let known = "SELECT chat, at, sealed FROM old_messages WHERE id = ?1";
    let mut known = turn.prepare_cached(known)?;
    let known = known.query_row([id], |row| {
        Ok(Known {
            chat: row.get(0)?,
            at: whole(row, 1)?,
            sealed: row.get(2)?,
        })
    });
    Ok(known.optional()?)
}

fn place(id: &str) -> String {
    format!("old {id}")
}

fn sealed(seal: &Seal, id: &str, last: &Last) -> Result<Vec<u8>> {
    seal.seal(&place(id), &serde_json::to_vec(last)?)
}

impl Store {
    /// `pictures` are those that are in the bucket, by the id of their message. Until
    /// `whole`, everything has the time it was written at.
    pub(super) async fn old_messages(
        &self,
        seal: Arc<Seal>,
        messages: Vec<OldMessage>,
        pictures: HashMap<String, Option<String>>,
        whole: bool,
    ) -> Result<Went> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut went = Went::default();
            for message in &messages {
                let one = One {
                    turn: &turn,
                    seal: &seal,
                    message,
                };
                if let Some(came) = one.bring(&pictures, whole, &mut went.numbers)? {
                    went.came.push(came);
                }
                got_to(&turn, message.number)?;
            }
            turn.commit()?;
            // Old words are in the newest changes as well, until those are put away.
            if went.numbers.changed + went.numbers.deleted > 0 {
                db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
            }
            Ok(went)
        })
        .await
    }

    /// The last step of a run.
    pub(super) async fn old_reads(&self, reads: Vec<OldRead>, upto: i64) -> Result<Went> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut went = Went::default();
            for one in &reads {
                went.came.extend(read(&turn, one)?);
            }
            got_to(&turn, upto)?;
            turn.execute("UPDATE old_server SET whole = 1", [])?;
            turn.commit()?;
            Ok(went)
        })
        .await
    }

    /// Whether a message isn't here yet, and wasn't deleted before it could be.
    pub(super) async fn old_is_new(&self, id: String) -> Result<bool> {
        self.with(move |db| {
            let known = "SELECT 1 FROM old_messages WHERE id = ?1";
            Ok(!db.prepare_cached(known)?.exists([id])?)
        })
        .await
    }

    pub(super) async fn old_person(&self, id: String) -> Result<Option<String>> {
        self.with(move |db| person(&db.transaction()?, &id)).await
    }
}

struct One<'a> {
    turn: &'a Transaction<'a>,
    seal: &'a Seal,
    message: &'a OldMessage,
}

impl One<'_> {
    fn bring(
        &self,
        pictures: &HashMap<String, Option<String>>,
        whole: bool,
        numbers: &mut Numbers,
    ) -> Result<Option<Came>> {
        let message = self.message;
        let writer = person(self.turn, &message.from)?;
        let (Some(writer), Some(other)) = (writer, person(self.turn, &message.to)?) else {
            return Ok(None);
        };
        let db = Turn {
            db: self.turn,
            seal: self.seal,
            me: &writer,
        };
        let at = match known(self.turn, &message.id)? {
            Some(known) if message.deleted => {
                let gone = known.sealed.is_some() && db.delete(&other, known.at)?.is_ok();
                numbers.deleted += u64::from(gone);
                gone.then_some(known.at)
            }
            Some(known) => {
                let at = known.at;
                let changed = self.change(&db, known)?;
                numbers.changed += u64::from(changed);
                changed.then_some(at)
            }
            None if message.deleted => None,
            None => {
                let picture = pictures.get(&message.id);
                let at = self.write(&db, &other, picture, whole)?;
                numbers.messages += u64::from(at.is_some());
                numbers.pictures += u64::from(at.is_some() && picture.is_some());
                at
            }
        };
        Ok(at.map(|at| Came::Message {
            by: writer,
            to: other,
            at,
        }))
    }

    /// `picture` is missing when it couldn't be brought. Then what's left is brought, if
    /// that is anything.
    fn write(
        &self,
        db: &Turn,
        other: &str,
        picture: Option<&Option<String>>,
        whole: bool,
    ) -> Result<Option<u64>> {
        let message = self.message;
        let words = self.words()?;
        if words.is_empty() && picture.is_none() {
            return Ok(None);
        }
        let chat = db.open(other)?;
        let at = self.at(chat, whole)?;
        let said = Said { words, file: None };
        let answers = message.answers.as_deref();
        let answered = answers.map(|id| known(self.turn, id)).transpose()?;
        let answered = answered.flatten().filter(|one| one.chat == chat);
        let pinned = message.pinned && self.may_pin(chat)?;
        self.turn.execute(
            "INSERT INTO messages (chat, at, writer, mark, changed, sealed, reply, edited, pinned)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                chat,
                at as i64,
                db.me,
                message.id,
                db.changes(chat)? as i64,
                db.sealed(chat, at, db.me, said)?,
                answered.as_ref().map(|one| one.at as i64),
                message.edited.is_some(),
                pinned
            ],
        )?;
        if let Some(Some(version)) = picture {
            put_in(self.turn, chat, at, version)?;
        }
        let waits = answers.filter(|_| answered.is_none());
        self.turn.execute(
            "INSERT INTO old_messages (id, chat, at, sealed, answers) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                message.id,
                chat,
                at as i64,
                sealed(self.seal, &message.id, &Last::of(message))?,
                waits
            ],
        )?;
        // One that was changed later comes after its answers.
        self.turn.execute(
            "UPDATE messages SET reply = ?3 WHERE chat = ?1
             AND at IN (SELECT at FROM old_messages WHERE answers = ?2 AND chat = ?1)",
            params![chat, message.id, at as i64],
        )?;
        let answered = "UPDATE old_messages SET answers = NULL WHERE answers = ?1";
        self.turn.execute(answered, [&message.id])?;

        let kept = find(self.turn, chat, at)?.context("a message is gone")?;
        self.react(db, &kept, &Last::default())?;
        Ok(Some(at))
    }

    /// Old ones stand where they always did. One that comes after somebody wrote here
    /// already is the newest, or nobody would see it further up.
    fn at(&self, chat: i64, whole: bool) -> Result<u64> {
        let newest = "SELECT coalesce(max(at), 0) FROM messages WHERE chat = ?1";
        let newest: i64 = self.turn.query_row(newest, [chat], |row| row.get(0))?;
        let mut at = self.message.at;
        if whole && at <= newest {
            at = millis()?.max(newest + 1);
        }
        while find(self.turn, chat, at as u64)?.is_some() {
            at += 1;
        }
        Ok(at as u64)
    }

    fn change(&self, db: &Turn, known: Known) -> Result<bool> {
        let message = self.message;
        let kept = find(self.turn, known.chat, known.at)?.context("a message is gone")?;
        let (Some(before), Some(said)) = (known.sealed, kept.said(self.seal)?) else {
            return Ok(false);
        };
        let before = self.seal.open(&place(&message.id), &before)?;
        let before: Last = serde_json::from_slice(&before)
            .map_err(|_| anyhow!("what an old message was isn't what it was"))?;
        let now = Last::of(message);
        if before == now {
            return Ok(false);
        }

        let mut changed = false;
        let words = self.words()?;
        if before.edited != now.edited && words != said.words {
            db.say(&kept, Said { words, ..said })?;
            changed = true;
        }
        if before.pinned != now.pinned
            && kept.pinned != now.pinned
            && (!now.pinned || self.may_pin(kept.chat)?)
        {
            db.put_pin(&kept, now.pinned)?;
            changed = true;
        }
        changed |= self.react(db, &kept, &before)?;
        if changed {
            db.touch(kept.chat, kept.at)?;
        }
        self.turn.execute(
            "UPDATE old_messages SET sealed = ?2 WHERE id = ?1",
            params![message.id, sealed(self.seal, &message.id, &now)?],
        )?;
        Ok(changed)
    }

    fn may_pin(&self, chat: i64) -> Result<bool> {
        let many = "SELECT count(*) FROM messages WHERE chat = ?1 AND pinned";
        let many = self.turn.query_row(many, [chat], |row| whole(row, 0))?;
        Ok(many < MOST_PINS as u64)
    }

    /// Only what is different from `before`.
    fn react(&self, db: &Turn, kept: &Kept, before: &Last) -> Result<bool> {
        let now = &self.message.reactions;
        let mut reactions = kept.reactions(self.seal)?;
        let was = reactions.clone();
        for (emoji, who) in before.reactions.iter().filter(|one| !now.contains(one)) {
            let Some(who) = person(self.turn, who)? else {
                continue;
            };
            for (_, by) in reactions.iter_mut().filter(|(one, _)| one == emoji) {
                by.retain(|one| *one != who);
            }
            reactions.retain(|(_, by)| !by.is_empty());
        }
        for (emoji, who) in now.iter().filter(|one| !before.reactions.contains(one)) {
            let (Some(emoji), Some(who)) = (good_emoji(emoji), person(self.turn, who)?) else {
                continue;
            };
            let many = reactions.len();
            let all: usize = reactions.iter().map(|(_, by)| by.len()).sum();
            match reactions.iter_mut().find(|(one, _)| one == emoji) {
                Some((_, by)) if by.contains(&who) => {}
                _ if all >= MOST_REACTIONS => {}
                Some((_, by)) => by.push(who),
                None if many >= MOST_EMOJI => {}
                None => reactions.push((emoji.to_string(), vec![who])),
            }
        }
        if reactions == was {
            return Ok(false);
        }
        db.put_reactions(kept, &reactions)?;
        Ok(true)
    }

    /// Whoever is named in it is named by their name, and not by their old id.
    fn words(&self) -> Result<String> {
        let mut words = String::new();
        let mut rest = self.message.words.trim();
        while let Some((before, after)) = rest.split_once("<@") {
            words += before;
            let named = after.split_once('>');
            let named = named.map(|(id, after)| Ok::<_, anyhow::Error>((self.name(id)?, after)));
            rest = match named.transpose()? {
                Some((Some(name), after)) => {
                    words += "@";
                    words += &name;
                    after
                }
                _ => {
                    words += "<@";
                    after
                }
            };
        }
        Ok(words + rest)
    }

    fn name(&self, old: &str) -> Result<Option<String>> {
        let name = "SELECT name FROM people JOIN old_people ON person = people.id
             WHERE old_people.id = ?1";
        let mut name = self.turn.prepare_cached(name)?;
        Ok(name.query_row([old], |row| row.get(0)).optional()?)
    }
}

/// Of here and there, the further one counts.
fn read(turn: &Transaction, old: &OldRead) -> Result<Option<Came>> {
    let (Some(me), Some(friend)) = (person(turn, &old.person)?, person(turn, &old.friend)?) else {
        return Ok(None);
    };
    let Some(chat) = chat_of(turn, &me, &friend)? else {
        return Ok(None);
    };
    // Its ids are in the order of the messages. Before it kept them there was only a time.
    let at: Option<i64> = turn.query_row(
        "SELECT max(at) FROM old_messages JOIN messages USING (chat, at)
         WHERE chat = ?1 AND writer = ?2 AND iif(?3 IS NULL, at <= ?4, old_messages.id <= ?3)",
        params![chat, friend, old.id, old.at],
        |row| row.get(0),
    )?;
    let further = turn.execute(
        "UPDATE in_chat SET read = ?3 WHERE person = ?1 AND chat = ?2 AND read < ?3",
        params![me, chat, at],
    )?;
    turn.execute(
        "UPDATE in_chat SET shown = read WHERE person = ?1 AND chat = ?2 AND shown < read
         AND (SELECT status FROM people WHERE id = ?1) <> ?3",
        params![me, chat, Status::Offline.word()],
    )?;
    Ok((further > 0).then_some(Came::Read { one: me, friend }))
}
