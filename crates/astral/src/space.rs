//! How much of Astral someone uses, and whether there's room for more.

use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::State;
use rusqlite::{Connection, OptionalExtension};
use shared::{Space, Takes, size};

use crate::app::Astral;
use crate::person::Someone;
use crate::problem::Problem;
use crate::store::{Store, whole};

/// What someone may keep. NULL for an admin, who has no limit.
pub const LIMIT: &str = "CASE WHEN people.role IS NULL THEN
    coalesce(people.space, (SELECT number FROM settings WHERE what = 'space')) END";

pub async fn mine<S: Someone>(
    State(astral): State<Arc<Astral>>,
    someone: S,
) -> Result<Json<Space>, Problem> {
    let me = someone.person().id;
    let space = astral.store.with(move |db| space(db, &me)).await?;
    Ok(Json(space))
}

pub fn space(db: &Connection, person: &str) -> Result<Space> {
    let mut rows = db.prepare_cached(
        "SELECT what, sum(size) AS total FROM takes WHERE person = ?1
         GROUP BY what HAVING total > 0 ORDER BY total DESC, what",
    )?;
    let things = rows.query_map([person], |row| {
        Ok(Takes {
            what: row.get(0)?,
            size: whole(row, 1)?,
        })
    })?;
    let things = things.collect::<rusqlite::Result<Vec<_>>>()?;
    let limit = format!("SELECT {LIMIT} FROM people WHERE id = ?1");
    let limit = db.query_row(&limit, [person], |row| row.get::<_, Option<i64>>(0))?;
    Ok(Space {
        used: things.iter().map(|thing| thing.size).sum(),
        limit: limit.map(|limit| limit.max(0) as u64),
        things,
    })
}

/// Why something doesn't fit in the place of what's there now. Something no bigger always
/// fits, or whoever is over the limit could never get under it.
pub fn no_room(space: &Space, now: u64, new: u64) -> Option<String> {
    let limit = space.limit?;
    if new <= now || space.used.saturating_sub(now) + new <= limit {
        return None;
    }
    let (used, limit, new) = (size(space.used), size(limit), size(new));
    let mut why =
        format!("There's no room for that. It takes {new}, and you use {used} of {limit}.");
    if let Some(most) = space.things.first() {
        why += &format!(" The most goes to your {}, {}.", most.what, size(most.size));
    }
    Some(why)
}

impl Store {
    pub async fn fits_match(&self, host: String, lobby: String, new: u64) -> Result<bool> {
        self.with(move |db| {
            let now = db.query_row(
                "SELECT octet_length(block) FROM matches
                 JOIN lobbies ON lobbies.id = matches.lobby
                 WHERE lobby = ?1 AND host = ?2",
                [&lobby, &host],
                |row| whole(row, 0),
            );
            let now = now.optional()?.unwrap_or(0);
            Ok(no_room(&space(db, &host)?, now, new).is_none())
        })
        .await
    }
}
