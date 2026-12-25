//! Lobbies on disk.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use shared::Make;

use crate::friends::{are_friends, blocks};
use crate::lobby::{Asked, Lobby, Sitting};
use crate::store::{Person, Store, now};

/// A host's copy of its match.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub number: u64,
    pub version: u64,
    pub block: String,
}

impl Store {
    /// Everyone in them is away until their `cup` is back.
    pub async fn lobbies(&self) -> Result<Vec<(Lobby, Option<Match>)>> {
        self.with(|db| {
            let mut rows = db.prepare(
                "SELECT id, game, version, seats, waits, moves, running, host, number FROM lobbies",
            )?;
            let lobbies = rows.query_map([], |row| {
                Ok(Lobby {
                    id: row.get(0)?,
                    made: Make {
                        game: row.get(1)?,
                        version: row.get(2)?,
                        seats: row.get(3)?,
                        waits: row.get(4)?,
                        moves: row.get(5)?,
                    },
                    running: row.get(6)?,
                    host: row.get(7)?,
                    number: whole(row, 8)?,
                    people: Vec::new(),
                    invites: Vec::new(),
                })
            })?;
            let mut lobbies = lobbies.collect::<rusqlite::Result<Vec<_>>>()?;
            for lobby in &mut lobbies {
                lobby.people = people(db, &lobby.id, now()?)?;
                lobby.invites = invites(db, &lobby.id)?;
            }
            let with_match = |lobby: Lobby| Ok((a_match(db, &lobby.id)?, lobby));
            let all: Result<Vec<_>> = lobbies.into_iter().map(with_match).collect();
            Ok(all?
                .into_iter()
                .map(|(kept, lobby)| (lobby, kept))
                .collect())
        })
        .await
    }

    /// The whole of it, with the match when there is a newer one.
    pub async fn save_lobby(&self, lobby: Lobby, newer: Option<Match>) -> Result<()> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let made = &lobby.made;
            turn.execute(
                "INSERT INTO lobbies (id, game, version, seats, waits, moves, running, host, number)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (id) DO UPDATE SET running = ?7, host = ?8, number = ?9",
                params![
                    lobby.id,
                    made.game,
                    made.version,
                    made.seats,
                    made.waits,
                    made.moves,
                    lobby.running,
                    lobby.host,
                    i64::try_from(lobby.number)?
                ],
            )?;
            for old in ["in_lobby", "invites"] {
                turn.execute(&format!("DELETE FROM {old} WHERE lobby = ?1"), [&lobby.id])?;
            }
            for (came, one) in lobby.people.iter().enumerate() {
                turn.execute(
                    "INSERT INTO in_lobby (lobby, person, came, chair, seat, away)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        lobby.id,
                        one.person.id,
                        came as i64,
                        one.chair,
                        one.seat,
                        one.away
                    ],
                )?;
            }
            for asked in &lobby.invites {
                turn.execute(
                    "INSERT INTO invites (lobby, person, asker, since, declined)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        lobby.id,
                        asked.person.id,
                        asked.by.id,
                        asked.since,
                        asked.declined
                    ],
                )?;
            }
            if let Some(newer) = &newer {
                keep(&turn, &lobby.id, newer)?;
            }
            Ok(turn.commit()?)
        })
        .await
    }

    pub async fn save_match(&self, lobby: String, newer: Match) -> Result<()> {
        self.with(move |db| {
            let turn = db.transaction()?;
            keep(&turn, &lobby, &newer)?;
            Ok(turn.commit()?)
        })
        .await
    }

    pub async fn forget_lobby(&self, lobby: String) -> Result<()> {
        self.with(move |db| {
            db.execute("DELETE FROM lobbies WHERE id = ?1", [lobby])?;
            Ok(())
        })
        .await
    }

    /// None when they aren't friends.
    pub async fn friend(&self, me: String, friend: String) -> Result<Option<Person>> {
        self.with(move |db| {
            if !are_friends(db, &me, &friend)? {
                return Ok(None);
            }
            let name = "SELECT name FROM people WHERE id = ?1";
            let name = db.query_row(name, [&friend], |row| row.get(0));
            Ok(name.optional()?.map(|name| Person { id: friend, name }))
        })
        .await
    }

    /// Which of these someone blocked.
    pub async fn blocked_among(&self, me: String, people: Vec<Person>) -> Result<Vec<Person>> {
        self.with(move |db| {
            let mut blocked = Vec::new();
            for person in people {
                if blocks(db, &me, &person.id)? {
                    blocked.push(person);
                }
            }
            Ok(blocked)
        })
        .await
    }
}

fn keep(turn: &Transaction, lobby: &str, newer: &Match) -> Result<()> {
    turn.execute(
        "INSERT INTO matches (lobby, number, version, block) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (lobby) DO UPDATE SET number = ?2, version = ?3, block = ?4",
        params![
            lobby,
            i64::try_from(newer.number)?,
            i64::try_from(newer.version)?,
            newer.block
        ],
    )?;
    Ok(())
}

fn people(db: &Connection, lobby: &str, now: i64) -> Result<Vec<Sitting>> {
    let mut rows = db.prepare_cached(
        "SELECT people.id, people.name, chair, seat, away FROM in_lobby
         JOIN people ON people.id = in_lobby.person WHERE lobby = ?1 ORDER BY came",
    )?;
    let people = rows.query_map([lobby], |row| {
        Ok(Sitting {
            person: Person {
                id: row.get(0)?,
                name: row.get(1)?,
            },
            chair: row.get(2)?,
            seat: row.get(3)?,
            away: Some(row.get::<_, Option<i64>>(4)?.unwrap_or(now)),
        })
    })?;
    Ok(people.collect::<rusqlite::Result<_>>()?)
}

fn invites(db: &Connection, lobby: &str) -> Result<Vec<Asked>> {
    let mut rows = db.prepare_cached(
        "SELECT them.id, them.name, asker.id, asker.name, invites.since, declined FROM invites
         JOIN people AS them ON them.id = invites.person
         JOIN people AS asker ON asker.id = invites.asker
         WHERE lobby = ?1 ORDER BY invites.since, them.id",
    )?;
    let person = |id, name| Person { id, name };
    let invites = rows.query_map([lobby], |row| {
        Ok(Asked {
            person: person(row.get(0)?, row.get(1)?),
            by: person(row.get(2)?, row.get(3)?),
            since: row.get(4)?,
            declined: row.get(5)?,
        })
    })?;
    Ok(invites.collect::<rusqlite::Result<_>>()?)
}

fn a_match(db: &Connection, lobby: &str) -> Result<Option<Match>> {
    let kept = "SELECT number, version, block FROM matches WHERE lobby = ?1";
    let kept = db.query_row(kept, [lobby], |row| {
        Ok(Match {
            number: whole(row, 0)?,
            version: whole(row, 1)?,
            block: row.get(2)?,
        })
    });
    Ok(kept.optional()?)
}

// SQLite has no unsigned numbers, and nothing below zero is ever written.
fn whole(row: &Row, column: usize) -> rusqlite::Result<u64> {
    Ok(row.get::<_, i64>(column)?.max(0) as u64)
}
