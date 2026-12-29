use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter,
};
use shared::{Change, Changed, Friends, Other, PICTURE, ROW, Status, friend_code};

use crate::app::Astral;
use crate::chats::chat_of;
use crate::person::Someone;
use crate::problem::Problem;
use crate::profile::SHOWN;
use crate::store::{Session, Store, now};

pub async fn list(
    State(astral): State<Arc<Astral>>,
    session: Session,
) -> Result<Json<Friends>, Problem> {
    Ok(Json(friends_of(&astral, session.person.id).await?))
}

pub(crate) async fn friends_of(astral: &Astral, me: String) -> Result<Friends> {
    let (mut friends, everyone) = astral.store.friends(me).await?;
    for (mut friend, status) in everyone {
        let status = match status {
            Status::Online if astral.online.is_idle(&friend.id) => Status::Away,
            status => status,
        };
        // Hidden and not here have to look the same.
        if status != Status::Offline && astral.online.has(&friend.id) {
            friend.status = Some(status);
            friends.online.push(friend);
        } else {
            friends.offline.push(friend);
        }
    }
    Ok(friends)
}

pub async fn status<S: Someone>(
    State(astral): State<Arc<Astral>>,
    someone: S,
    Json(status): Json<Status>,
) -> Result<StatusCode, Problem> {
    let me = someone.person().id;
    let seen = astral.store.show(me.clone(), status).await?;
    astral.news.about(&me);
    if seen {
        astral.tell_seen(&me).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn change<S: Someone>(
    State(astral): State<Arc<Astral>>,
    someone: S,
    Json(change): Json<Change>,
) -> Result<Json<Changed>, Problem> {
    let me = someone.person().id;
    let parts = matches!(
        change,
        Change::Remove { .. } | Change::Block { .. } | Change::Unblock { .. }
    );
    let (went, other) = astral.store.change(me.clone(), change).await?;
    if let Some((other, turned)) = other {
        astral.news.tell(&[&me, &other]);
        // It can change which lobbies they're asked to.
        if parts {
            astral.parted(&me, &other).await?;
        }
        // Which chats there are changes with a friendship, and with their own blocks.
        astral.tell_chats(&me).await?;
        if turned {
            astral.tell_chats(&other).await?;
        }
    }
    Ok(Json(went))
}

impl Astral {
    async fn parted(&self, one: &str, other: &str) -> Result<()> {
        self.part(one, other).await;
        self.part_calls(one, other).await?;
        self.lobbies.yours(one).await?;
        self.lobbies.yours(other).await
    }

    /// Something between these two changed on disk, not here.
    pub(crate) async fn are_different(&self, one: &str, other: &str) -> Result<()> {
        self.news.tell(&[one, other]);
        let friend = self.store.friend(one.to_string(), other.to_string());
        if friend.await?.is_none() {
            self.parted(one, other).await?;
        }
        Ok(())
    }
}

impl Store {
    /// Whether friends can see now that they read something while hidden.
    async fn show(&self, me: String, status: Status) -> Result<bool> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let show = "UPDATE people SET status = ?2 WHERE id = ?1";
            turn.execute(show, [&me, status.word()])?;
            let seen = "UPDATE in_chat SET shown = read WHERE person = ?1 AND shown < read";
            let seen = status != Status::Offline && turn.execute(seen, [&me])? > 0;
            turn.commit()?;
            Ok(seen)
        })
        .await
    }

    /// The friends come apart from the rest: who is connected isn't kept here.
    async fn friends(&self, me: String) -> Result<(Friends, Vec<(Other, Status)>)> {
        self.with(move |db| {
            let db = db.transaction()?;
            let mine = "SELECT code, status, (SELECT id FROM old_people WHERE person = ?1)
                 FROM people WHERE id = ?1";
            let (code, status, old) = db.query_row(mine, [&me], |row| {
                Ok((row.get(0)?, row.get::<_, String>(1)?, row.get(2)?))
            })?;
            let mut everyone = others(
                &db,
                &me,
                &format!(
                    "SELECT friend AS id, since, (
                         SELECT text FROM profile
                         WHERE person = friend AND what = '{PICTURE}' AND {SHOWN}
                     ) AS picture FROM friends WHERE person = ?1"
                ),
            )?;
            for (friend, what, text) in looks(&db, &me)? {
                let mut friends = everyone.iter_mut().map(|(other, _)| other);
                if let Some(friend) = friends.find(|other| other.id == friend) {
                    friend.look.insert(what, text);
                }
            }
            let only = |who| -> Result<Vec<Other>> {
                let who = format!("SELECT id, since, NULL AS picture FROM ({who})");
                let others = others(&db, &me, &who)?;
                let others = others.into_iter();
                Ok(others
                    .map(|(other, _)| Other {
                        code: None,
                        ..other
                    })
                    .collect())
            };
            let friends = Friends {
                code,
                old,
                status: known(&status)?,
                online: Vec::new(),
                offline: Vec::new(),
                asking: only(
                    "SELECT asker AS id, since FROM requests WHERE asked = ?1
                     AND asker NOT IN (SELECT blocked FROM blocks WHERE person = ?1)",
                )?,
                asked: only("SELECT asked AS id, since FROM requests WHERE asker = ?1")?,
                blocked: only("SELECT blocked AS id, since FROM blocks WHERE person = ?1")?,
            };
            Ok((friends, everyone))
        })
        .await
    }

    pub(crate) async fn friend_ids(&self, me: String) -> Result<Vec<String>> {
        self.with(move |db| {
            let friends = "SELECT friend FROM friends WHERE person = ?1";
            let mut rows = db.prepare_cached(friends)?;
            let friends = rows.query_map([&me], |row| row.get(0))?;
            Ok(friends.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    /// Looks and changes in one step, so two people can't get in between each other.
    /// Also says who the other one is, and whether a friendship began or ended.
    async fn change(
        &self,
        me: String,
        change: Change,
    ) -> Result<(Changed, Option<(String, bool)>)> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let other = match &change {
                Change::Add { code } => whose(&turn, code)?.map(|(id, _)| id),
                Change::Accept { id }
                | Change::Decline { id }
                | Change::Remove { id }
                | Change::Block { id }
                | Change::Unblock { id } => Some(id.clone()),
            };
            let friends = |other: &String| are_friends(&turn, &me, other);
            let were = other.as_ref().map(friends).transpose()?;
            let went = match change {
                Change::Add { code } => add(&turn, &me, &code)?,
                Change::Accept { id } => {
                    let there = asks(&turn, &id, &me)? && !blocks(&turn, &me, &id)?;
                    if there {
                        befriend(&turn, &me, &id, now()?)?;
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
            let are = other.as_ref().map(friends).transpose()?;
            turn.commit()?;
            Ok((went, other.map(|other| (other, were != are))))
        })
        .await
    }
}

fn whose(turn: &Transaction, code: &str) -> Result<Option<(String, String)>> {
    let Some(code) = friend_code(code) else {
        return Ok(None);
    };
    let whose = "SELECT id, name FROM people WHERE code = ?1";
    let whose = turn.query_row(whose, [code], |row| Ok((row.get(0)?, row.get(1)?)));
    Ok(whose.optional()?)
}

fn add(turn: &Transaction, me: &str, code: &str) -> Result<Changed> {
    let Some((id, name)) = whose(turn, code)? else {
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
        befriend(turn, me, &id, now()?)?;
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
    if !known && !asks(turn, id, me)? && chat_of(turn, me, id)?.is_none() {
        return Ok(done(blocks(turn, me, id)?));
    }
    turn.execute(
        "INSERT OR IGNORE INTO blocks (person, blocked, since) VALUES (?1, ?2, ?3)",
        params![me, id, now()?],
    )?;
    Ok(Changed::Done)
}

pub(crate) fn befriend(turn: &Transaction, one: &str, other: &str, since: i64) -> Result<()> {
    take_back(turn, one, other)?;
    take_back(turn, other, one)?;
    turn.execute(
        "INSERT INTO friends (person, friend, since) VALUES (?1, ?2, ?3), (?2, ?1, ?3)",
        params![one, other, since],
    )?;
    Ok(())
}

/// Also takes each out of the other's groups, so becoming friends again later shows
/// nothing by itself.
pub(crate) fn part(turn: &Transaction, one: &str, other: &str) -> Result<bool> {
    for (person, friend) in [(one, other), (other, one)] {
        turn.execute(
            "DELETE FROM members WHERE friend = ?2
             AND in_group IN (SELECT id FROM friend_groups WHERE person = ?1)",
            [person, friend],
        )?;
    }
    let parted = turn.execute(
        "DELETE FROM friends WHERE (person = ?1 AND friend = ?2) OR (person = ?2 AND friend = ?1)",
        [one, other],
    )?;
    Ok(parted > 0)
}

pub(crate) fn take_back(turn: &Transaction, asker: &str, asked: &str) -> Result<bool> {
    let request = "DELETE FROM requests WHERE asker = ?1 AND asked = ?2";
    Ok(turn.execute(request, [asker, asked])? > 0)
}

pub(crate) fn are_friends(db: &Connection, one: &str, other: &str) -> Result<bool> {
    let friends = "SELECT 1 FROM friends WHERE person = ?1 AND friend = ?2";
    Ok(db.prepare_cached(friends)?.exists([one, other])?)
}

pub(crate) fn asks(db: &Connection, asker: &str, asked: &str) -> Result<bool> {
    let request = "SELECT 1 FROM requests WHERE asker = ?1 AND asked = ?2";
    Ok(db.prepare_cached(request)?.exists([asker, asked])?)
}

pub(crate) fn blocks(db: &Connection, person: &str, blocked: &str) -> Result<bool> {
    let block = "SELECT 1 FROM blocks WHERE person = ?1 AND blocked = ?2";
    Ok(db.prepare_cached(block)?.exists([person, blocked])?)
}

fn others(db: &Connection, me: &str, who: &str) -> Result<Vec<(Other, Status)>> {
    let mut rows = db.prepare_cached(&format!(
        "SELECT people.id, people.name, who.since, people.status, who.picture,
             old_people.id, iif(old_people.id IS NULL, NULL, people.code)
         FROM ({who}) AS who
         JOIN people ON people.id = who.id
         LEFT JOIN old_people ON old_people.person = people.id
         ORDER BY people.name COLLATE NOCASE, who.since, people.id"
    ))?;
    // Only the one with pictures asks for it twice.
    let of = vec![me; rows.parameter_count()];
    let others = rows.query_map(params_from_iter(of), |row| {
        let other = Other {
            id: row.get(0)?,
            name: row.get(1)?,
            since: row.get(2)?,
            status: None,
            picture: row.get(4)?,
            look: BTreeMap::new(),
            old: row.get(5)?,
            code: row.get(6)?,
        };
        Ok((other, row.get::<_, String>(3)?))
    })?;
    others
        .map(|row| {
            let (other, status) = row?;
            Ok((other, known(&status)?))
        })
        .collect()
}

/// How their friends' rows look, as far as they see it.
fn looks(db: &Connection, me: &str) -> Result<Vec<(String, String, String)>> {
    let row = ROW.map(|word| format!("'{word}'")).join(", ");
    let mut rows = db.prepare_cached(&format!(
        "SELECT profile.person, what, text FROM friends
         JOIN profile ON profile.person = friends.friend
         WHERE friends.person = ?1 AND what IN ({row}) AND {SHOWN}"
    ))?;
    let looks = rows.query_map([me, me], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok(looks.collect::<rusqlite::Result<_>>()?)
}

fn known(status: &str) -> Result<Status> {
    status.parse().map_err(anyhow::Error::msg)
}

fn done(something: bool) -> Changed {
    match something {
        true => Changed::Done,
        false => Changed::Gone,
    }
}
