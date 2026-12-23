use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::State;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use shared::{Change, Changed, Friends, Other, friend_code};

use crate::app::Astral;
use crate::problem::Problem;
use crate::store::{Session, Store, now};

pub async fn list(
    State(astral): State<Arc<Astral>>,
    session: Session,
) -> Result<Json<Friends>, Problem> {
    let mut friends = astral.store.friends(session.person.id).await?;
    let everyone = std::mem::take(&mut friends.offline);
    (friends.online, friends.offline) = everyone
        .into_iter()
        .partition(|friend| astral.online.has(&friend.id));
    Ok(Json(friends))
}

pub async fn change(
    State(astral): State<Arc<Astral>>,
    session: Session,
    Json(change): Json<Change>,
) -> Result<Json<Changed>, Problem> {
    Ok(Json(astral.store.change(session.person.id, change).await?))
}

impl Store {
    /// Every friend is under `offline`: who is connected isn't kept here.
    async fn friends(&self, me: String) -> Result<Friends> {
        self.with(move |db| {
            let db = db.transaction()?;
            Ok(Friends {
                code: db.query_row("SELECT code FROM people WHERE id = ?1", [&me], |row| {
                    row.get(0)
                })?,
                online: Vec::new(),
                offline: others(
                    &db,
                    &me,
                    "SELECT friend AS id, since FROM friends WHERE person = ?1",
                )?,
                asking: others(
                    &db,
                    &me,
                    "SELECT asker AS id, since FROM requests WHERE asked = ?1
                     AND asker NOT IN (SELECT blocked FROM blocks WHERE person = ?1)",
                )?,
                asked: others(
                    &db,
                    &me,
                    "SELECT asked AS id, since FROM requests WHERE asker = ?1",
                )?,
                blocked: others(
                    &db,
                    &me,
                    "SELECT blocked AS id, since FROM blocks WHERE person = ?1",
                )?,
            })
        })
        .await
    }

    /// Looks and changes in one step, so two people can't get in between each other.
    async fn change(&self, me: String, change: Change) -> Result<Changed> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let went = match change {
                Change::Add { code } => add(&turn, &me, &code)?,
                Change::Accept { id } => {
                    let there = asks(&turn, &id, &me)? && !blocks(&turn, &me, &id)?;
                    if there {
                        befriend(&turn, &me, &id)?;
                    }
                    done(there)
                }
                Change::Decline { id } => done(take_back(&turn, &id, &me)?),
                Change::Remove { id } => {
                    let friends = part(&turn, &me, &id)?;
                    done(take_back(&turn, &me, &id)? || friends)
                }
                Change::Block { id } => block(&turn, &me, &id)?,
                Change::Unblock { id } => {
                    let unblock = "DELETE FROM blocks WHERE person = ?1 AND blocked = ?2";
                    done(turn.execute(unblock, [&me, &id])? > 0)
                }
            };
            turn.commit()?;
            Ok(went)
        })
        .await
    }
}

fn add(turn: &Transaction, me: &str, code: &str) -> Result<Changed> {
    let Some(code) = friend_code(code) else {
        return Ok(Changed::NoSuchCode);
    };
    let whose = turn.query_row(
        "SELECT id, name FROM people WHERE code = ?1",
        [code],
        |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
    );
    let Some((id, name)) = whose.optional()? else {
        return Ok(Changed::NoSuchCode);
    };
    if id == me {
        return Ok(Changed::YourOwn);
    }
    if blocks(turn, me, &id)? {
        return Ok(Changed::Blocked { name });
    }
    if are_friends(turn, me, &id)? {
        return Ok(Changed::Already { name });
    }
    if asks(turn, &id, me)? {
        befriend(turn, me, &id)?;
        return Ok(Changed::Friends { name });
    }
    // Someone who blocked them never sees it, and nothing here gives that away.
    turn.execute(
        "INSERT OR IGNORE INTO requests (asker, asked, since) VALUES (?1, ?2, ?3)",
        params![me, id, now()?],
    )?;
    Ok(Changed::Asked { name })
}

/// Only someone they know. To the other person it looks like being removed.
fn block(turn: &Transaction, me: &str, id: &str) -> Result<Changed> {
    let known = part(turn, me, id)?;
    let known = take_back(turn, me, id)? || known;
    if !known && !asks(turn, id, me)? {
        return Ok(done(blocks(turn, me, id)?));
    }
    turn.execute(
        "INSERT OR IGNORE INTO blocks (person, blocked, since) VALUES (?1, ?2, ?3)",
        params![me, id, now()?],
    )?;
    Ok(Changed::Done)
}

fn befriend(turn: &Transaction, one: &str, other: &str) -> Result<()> {
    take_back(turn, one, other)?;
    take_back(turn, other, one)?;
    turn.execute(
        "INSERT INTO friends (person, friend, since) VALUES (?1, ?2, ?3), (?2, ?1, ?3)",
        params![one, other, now()?],
    )?;
    Ok(())
}

fn part(turn: &Transaction, one: &str, other: &str) -> Result<bool> {
    let parted = turn.execute(
        "DELETE FROM friends WHERE (person = ?1 AND friend = ?2) OR (person = ?2 AND friend = ?1)",
        [one, other],
    )?;
    Ok(parted > 0)
}

fn take_back(turn: &Transaction, asker: &str, asked: &str) -> Result<bool> {
    let request = "DELETE FROM requests WHERE asker = ?1 AND asked = ?2";
    Ok(turn.execute(request, [asker, asked])? > 0)
}

fn are_friends(db: &Connection, one: &str, other: &str) -> Result<bool> {
    let friends = "SELECT 1 FROM friends WHERE person = ?1 AND friend = ?2";
    Ok(db.prepare_cached(friends)?.exists([one, other])?)
}

fn asks(db: &Connection, asker: &str, asked: &str) -> Result<bool> {
    let request = "SELECT 1 FROM requests WHERE asker = ?1 AND asked = ?2";
    Ok(db.prepare_cached(request)?.exists([asker, asked])?)
}

fn blocks(db: &Connection, person: &str, blocked: &str) -> Result<bool> {
    let block = "SELECT 1 FROM blocks WHERE person = ?1 AND blocked = ?2";
    Ok(db.prepare_cached(block)?.exists([person, blocked])?)
}

fn others(db: &Connection, me: &str, who: &str) -> Result<Vec<Other>> {
    let mut rows = db.prepare_cached(&format!(
        "SELECT people.id, people.name, who.since FROM ({who}) AS who
         JOIN people ON people.id = who.id
         ORDER BY people.name COLLATE NOCASE, who.since, people.id"
    ))?;
    let others = rows.query_map([me], |row| {
        Ok(Other {
            id: row.get(0)?,
            name: row.get(1)?,
            since: row.get(2)?,
        })
    })?;
    Ok(others.collect::<rusqlite::Result<_>>()?)
}

fn done(something: bool) -> Changed {
    match something {
        true => Changed::Done,
        false => Changed::Gone,
    }
}
