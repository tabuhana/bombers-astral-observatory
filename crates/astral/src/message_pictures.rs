//! Pictures in messages. In the bucket they are encrypted like the words, and they go
//! with their message.

use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use shared::{Picture, Uploaded, picture_type};
use ulid::Ulid;

use crate::app::Astral;
use crate::chats::chat_of;
use crate::friends::are_friends;
use crate::pictures::{NEVER_CAME, NotMade, shown};
use crate::problem::Problem;
use crate::seal::Seal;
use crate::space::{no_room, space};
use crate::store::{Session, Store, now};

const DOTS: u32 = 2048;

/// Takes a picture for a message that is about to be written. The body is the file.
pub async fn put(
    State(astral): State<Arc<Astral>>,
    session: Session,
    body: Body,
) -> Result<Result<Json<Uploaded>, StatusCode>, Problem> {
    let (Some(bucket), Some(seal)) = (&astral.pictures.bucket, astral.messages.seal()) else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let made = match astral.pictures.make(body, DOTS).await? {
        Ok(made) => made,
        Err(NotMade::TooLarge) => return Ok(Err(StatusCode::PAYLOAD_TOO_LARGE)),
        Err(NotMade::Wrong(why)) => return Ok(Ok(Json(Uploaded::Wrong { why }))),
    };
    let me = session.person.id;
    let picture = Picture {
        version: format!("{}.{}", Ulid::generate(), made.ends),
        wide: made.wide,
        high: made.high,
    };
    let file = file(&me, &picture.version);
    let sealed = seal.seal(&place(&file), &made.bytes)?;
    let version = picture.version.clone();
    let size = sealed.len() as u64;
    let booked = astral
        .store
        .book_in_message(me, picture, file.clone(), size);
    if let Some(why) = booked.await? {
        return Ok(Ok(Json(Uploaded::Wrong { why })));
    }
    if let Err(why) = bucket.put(&file, sealed).await {
        eprintln!("problem: {why:#}");
        astral.store.measured(file, 0).await?;
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    }
    Ok(Ok(Json(Uploaded::Done { picture: version })))
}

/// Not there and not theirs to see get the same answer.
pub async fn get(
    State(astral): State<Arc<Astral>>,
    session: Session,
    Path((friend, version)): Path<(String, String)>,
) -> Result<Response, Problem> {
    let Some(kind) = picture_type(&version) else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let file = astral.store.file_in(session.person.id, friend, version);
    let Some(file) = file.await? else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let (Some(bucket), Some(seal)) = (&astral.pictures.bucket, astral.messages.seal()) else {
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    };
    let found = match bucket.get(&file).await {
        Ok(Some(found)) => found.bytes().await.map_err(Into::into),
        Ok(None) => return Ok(StatusCode::NOT_FOUND.into_response()),
        Err(why) => Err(why),
    };
    match found {
        Ok(sealed) => Ok(shown(kind, Body::from(open(seal, &file, &sealed)?))),
        Err(why) => {
            eprintln!("problem: {why:#}");
            Ok(StatusCode::SERVICE_UNAVAILABLE.into_response())
        }
    }
}

fn file(person: &str, version: &str) -> String {
    format!("messages/{person}/{version}")
}

fn place(file: &str) -> String {
    format!("picture {file}")
}

pub fn open(seal: &Seal, file: &str, sealed: &Bytes) -> Result<Vec<u8>> {
    seal.open(&place(file), sealed)
}

pub fn picture_of(db: &Connection, chat: i64, at: u64) -> Result<Option<Picture>> {
    let picture = "SELECT version, wide, high FROM message_pictures WHERE chat = ?1 AND at = ?2";
    let mut picture = db.prepare_cached(picture)?;
    let picture = picture.query_row(params![chat, at as i64], |row| {
        Ok(Picture {
            version: row.get(0)?,
            wide: row.get(1)?,
            high: row.get(2)?,
        })
    });
    Ok(picture.optional()?)
}

pub fn file_of(db: &Connection, chat: i64, at: u64) -> Result<Option<String>> {
    let file = "SELECT file FROM message_pictures WHERE chat = ?1 AND at = ?2";
    let mut file = db.prepare_cached(file)?;
    let file = file.query_row(params![chat, at as i64], |row| row.get(0));
    Ok(file.optional()?)
}

/// Whether it's theirs, and still waits for its message.
pub fn waits(db: &Connection, me: &str, version: &str) -> Result<bool> {
    let waits = "SELECT 1 FROM message_pictures JOIN leaving USING (file)
        WHERE version = ?1 AND person = ?2 AND at IS NULL AND after > ?3";
    Ok(db
        .prepare_cached(waits)?
        .exists(params![version, me, now()?])?)
}

pub fn put_in(db: &Connection, chat: i64, at: u64, version: &str) -> Result<()> {
    let file = "UPDATE message_pictures SET chat = ?2, at = ?3 WHERE version = ?1 RETURNING file";
    let of = params![version, chat, at as i64];
    let file: String = db.query_row(file, of, |row| row.get(0))?;
    db.execute("DELETE FROM leaving WHERE file = ?1", [file])?;
    Ok(())
}

impl Store {
    /// Written down before it's in the bucket, so one that never gets in a message is
    /// deleted too. Says why when there is no room.
    async fn book_in_message(
        &self,
        me: String,
        picture: Picture,
        file: String,
        size: u64,
    ) -> Result<Option<String>> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(why) = no_room(&space(&turn, &me)?, 0, size) {
                return Ok(Some(why));
            }
            turn.execute(
                "INSERT INTO leaving (file, after) VALUES (?1, ?2)",
                params![file, now()? + NEVER_CAME],
            )?;
            turn.execute(
                "INSERT INTO files (file, person, what, size) VALUES (?1, ?2, 'messages', ?3)",
                params![file, me, i64::try_from(size)?],
            )?;
            turn.execute(
                "INSERT INTO message_pictures (version, file, person, wide, high)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![picture.version, file, me, picture.wide, picture.high],
            )?;
            turn.commit()?;
            Ok(None)
        })
        .await
    }

    async fn file_in(&self, me: String, friend: String, version: String) -> Result<Option<String>> {
        self.with(move |db| {
            if !are_friends(db, &me, &friend)? {
                return Ok(None);
            }
            let chat = chat_of(db, &me, &friend)?;
            let file = "SELECT file FROM message_pictures WHERE version = ?1 AND chat = ?2";
            let file = db.query_row(file, params![version, chat], |row| row.get(0));
            Ok(file.optional()?)
        })
        .await
    }
}
