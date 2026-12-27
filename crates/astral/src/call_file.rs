//! Calls on disk: those going on, and what they leave in chats.

use std::sync::Arc;

use anyhow::{Result, bail};
use rusqlite::{Connection, Row, Transaction, TransactionBehavior, params};
use shared::Message;

use crate::call::{Answer, Away, Call, Ended, Ring, There};
use crate::chats::write_call;
use crate::seal::Seal;
use crate::store::{Person, Store, now, whole};

/// A call as it is in the chat of these two.
pub struct Line {
    pub by: String,
    pub to: String,
    pub message: Message,
}

impl Store {
    /// Everyone in them is away until their `cup` is back.
    pub async fn calls(&self, back: i64) -> Result<Vec<Call>> {
        self.with(move |db| {
            let mut rows = db.prepare("SELECT id, video, since, seen FROM calls")?;
            let calls = rows.query_map([], |row| {
                let mut call = Call::new(row.get(0)?, row.get(1)?, row.get(3)?);
                call.since = row.get(2)?;
                Ok(call)
            })?;
            let mut calls = calls.collect::<rusqlite::Result<Vec<_>>>()?;
            let until = now()? + back;
            for call in &mut calls {
                call.people = people(db, call, until)?;
                call.rings = rings(db, &call.id)?;
            }
            Ok(calls)
        })
        .await
    }

    /// The whole of each, or nothing. One that is over goes, and without a key for
    /// messages nothing is left of it.
    pub async fn save_calls(
        &self,
        calls: Vec<(Call, bool)>,
        seal: Option<Arc<Seal>>,
    ) -> Result<Vec<Line>> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // All of them first, as someone may go from one to another.
            for (call, _) in &calls {
                turn.execute("DELETE FROM calls WHERE id = ?1", [&call.id])?;
            }
            for (call, over) in &calls {
                if !over {
                    save(&turn, call)?;
                }
            }
            let mut lines = Vec::new();
            for ended in calls.iter().flat_map(|(call, _)| &call.ended) {
                if let Some(seal) = &seal
                    && let Some(message) = write_call(&turn, seal, ended)?
                {
                    let Ended { by, to, .. } = ended.clone();
                    lines.push(Line { by, to, message });
                }
            }
            turn.commit()?;
            Ok(lines)
        })
        .await
    }
}

fn save(turn: &Transaction, call: &Call) -> Result<()> {
    turn.execute(
        "INSERT INTO calls (id, video, since, seen) VALUES (?1, ?2, ?3, ?4)",
        params![call.id, call.video, call.since, call.seen],
    )?;
    for there in &call.people {
        turn.execute(
            "INSERT INTO in_call (person, call, chair, came, away) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                there.person.id,
                call.id,
                there.chair,
                i64::try_from(there.came)?,
                there.away.map(|away| away.since)
            ],
        )?;
    }
    for ring in &call.rings {
        let (answer, since) = match ring.answer {
            Answer::Waits => ("waits", None),
            Answer::Refused => ("refused", None),
            Answer::PickedUp { since } => ("picked-up", Some(since)),
        };
        turn.execute(
            "INSERT INTO rings (call, asked, asker, until, answer, since)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![call.id, ring.to.id, ring.by.id, ring.until, answer, since],
        )?;
    }
    Ok(())
}

fn person(row: &Row, id: usize, name: usize) -> rusqlite::Result<Person> {
    Ok(Person {
        id: row.get(id)?,
        name: row.get(name)?,
    })
}

fn people(db: &Connection, call: &Call, until: i64) -> Result<Vec<There>> {
    let mut rows = db.prepare_cached(
        "SELECT people.id, people.name, chair, came, away FROM in_call
         JOIN people ON people.id = in_call.person WHERE call = ?1 ORDER BY came",
    )?;
    let people = rows.query_map([&call.id], |row| {
        let since = row.get::<_, Option<i64>>(4)?.unwrap_or(call.seen);
        Ok(There {
            person: person(row, 0, 1)?,
            chair: row.get(2)?,
            came: whole(row, 3)?,
            away: Some(Away { since, until }),
        })
    })?;
    Ok(people.collect::<rusqlite::Result<_>>()?)
}

fn rings(db: &Connection, call: &str) -> Result<Vec<Ring>> {
    let mut rows = db.prepare_cached(
        "SELECT asker.id, asker.name, them.id, them.name, until, answer, since FROM rings
         JOIN people AS them ON them.id = rings.asked
         JOIN people AS asker ON asker.id = rings.asker
         WHERE call = ?1 ORDER BY until, them.id",
    )?;
    let mut rows = rows.query([call])?;
    let mut rings = Vec::new();
    while let Some(row) = rows.next()? {
        let answer: String = row.get(5)?;
        let answer = match (answer.as_str(), row.get(6)?) {
            ("waits", None) => Answer::Waits,
            ("refused", None) => Answer::Refused,
            ("picked-up", Some(since)) => Answer::PickedUp { since },
            _ => bail!("a ring has the answer {answer}"),
        };
        rings.push(Ring {
            by: person(row, 0, 1)?,
            to: person(row, 2, 3)?,
            until: row.get(4)?,
            answer,
        });
    }
    Ok(rings)
}
