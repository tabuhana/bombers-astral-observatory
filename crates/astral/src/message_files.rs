//! Pictures and files in messages. In the bucket they are encrypted like the words, and
//! they go with their message. A file goes by itself after a while.

use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::CONTENT_DISPOSITION;
use axum::response::{IntoResponse, Response};
use bucket::Bucket;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use shared::{
    Attached, FILE_STAYS, LARGEST_FILE, LARGEST_PICTURE, Picture, Uploaded, picture_type, safe_name,
};
use tokio::sync::OwnedSemaphorePermit;
use ulid::Ulid;

use crate::app::Astral;
use crate::chats::{chat_of, find, may_read};
use crate::person::Someone;
use crate::pictures::{NEVER_CAME, NotMade, shown};
use crate::problem::Problem;
use crate::remake::Made;
use crate::seal::Seal;
use crate::space::{no_room, space};
use crate::store::{Store, now, whole};

pub(crate) const DOTS: u32 = 2048;
const ANY: &str = "application/octet-stream";

type Went = Result<Result<Json<Uploaded>, StatusCode>, Problem>;

/// Takes a picture for a message that is about to be written. The body is the file.
pub async fn put_picture<S: Someone>(
    State(astral): State<Arc<Astral>>,
    someone: S,
    body: Body,
) -> Went {
    let Some((bucket, seal)) = astral.closed_bucket() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let made = match astral.pictures.make(body, DOTS, LARGEST_PICTURE).await? {
        Ok(made) => made,
        Err(NotMade::TooLarge) => return Ok(Err(StatusCode::PAYLOAD_TOO_LARGE)),
        Err(NotMade::Wrong(why)) => return Ok(Ok(Json(Uploaded::Wrong { why }))),
    };
    keep(
        &astral,
        bucket,
        seal,
        someone.person().id,
        New::picture(made),
    )
    .await
}

/// The same for any other file. Nothing ever looks at what's in it.
pub async fn put<S: Someone>(State(astral): State<Arc<Astral>>, someone: S, body: Body) -> Went {
    let Some((bucket, seal)) = astral.closed_bucket() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let _turn = astral.pictures.files.acquire().await?;
    let Ok(bytes) = to_bytes(body, LARGEST_FILE as usize).await else {
        return Ok(Err(StatusCode::PAYLOAD_TOO_LARGE));
    };
    if bytes.is_empty() {
        let why = "There's nothing in that file.".to_string();
        return Ok(Ok(Json(Uploaded::Wrong { why })));
    }
    let new = New {
        ends: "bin",
        dots: None,
        bytes: bytes.into(),
    };
    keep(&astral, bucket, seal, someone.person().id, new).await
}

pub(crate) struct New {
    ends: &'static str,
    dots: Option<(u32, u32)>,
    bytes: Vec<u8>,
}

impl New {
    pub fn picture(made: Made) -> Self {
        Self {
            ends: made.ends,
            dots: Some((made.wide, made.high)),
            bytes: made.bytes,
        }
    }
}

async fn keep(astral: &Astral, bucket: &Bucket, seal: &Seal, me: String, new: New) -> Went {
    let put = put_up(&astral.store, Some(bucket), seal, me, new).await?;
    Ok(match put {
        Put::There(version) => Ok(Json(Uploaded::Done { version })),
        Put::NoRoom(why) => Ok(Json(Uploaded::Wrong { why })),
        Put::Not(why) => {
            eprintln!("problem: {why:#}");
            Err(StatusCode::SERVICE_UNAVAILABLE)
        }
    })
}

pub(crate) enum Put {
    /// Its version, for the message it goes in.
    There(String),
    NoRoom(String),
    /// The bucket didn't take it.
    Not(anyhow::Error),
}

/// Without a bucket it's only written down, to try something on a copy.
pub(crate) async fn put_up(
    store: &Store,
    bucket: Option<&Bucket>,
    seal: &Seal,
    me: String,
    new: New,
) -> Result<Put> {
    let version = format!("{}.{}", Ulid::generate(), new.ends);
    let file = format!("messages/{me}/{version}");
    let size = new.bytes.len() as u64;
    let sealed = seal.seal(&place(&file), &new.bytes)?;
    drop(new.bytes);
    let books = Books {
        me,
        version: version.clone(),
        file: file.clone(),
        size,
        kept: sealed.len() as u64,
        dots: new.dots,
    };
    if let Some(why) = store.book_in_message(books).await? {
        return Ok(Put::NoRoom(why));
    }
    if let Some(bucket) = bucket
        && let Err(why) = bucket.put(&file, sealed).await
    {
        store.measured(file, 0).await?;
        return Ok(Put::Not(why));
    }
    Ok(Put::There(version))
}

struct Books {
    me: String,
    version: String,
    file: String,
    size: u64,
    /// How big it is encrypted, which is what counts.
    kept: u64,
    dots: Option<(u32, u32)>,
}

/// Not there and not theirs to see get the same answer.
pub async fn get<S: Someone>(
    State(astral): State<Arc<Astral>>,
    someone: S,
    Path((friend, version)): Path<(String, String)>,
) -> Result<Response, Problem> {
    let kind = picture_type(&version);
    let Some((bucket, seal)) = astral.closed_bucket() else {
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    };
    let me = someone.person().id;
    let file = astral.store.file_in(seal.clone(), me, friend, version);
    let Some((file, name)) = file.await? else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let turn = match kind {
        Some(_) => None,
        None => Some(astral.pictures.giving.clone().acquire_owned().await?),
    };
    let found = match bucket.get(&file).await {
        Ok(Some(found)) => found.bytes().await.map_err(Into::into),
        Ok(None) => return Ok(StatusCode::NOT_FOUND.into_response()),
        Err(why) => Err(why),
    };
    match found {
        Ok(sealed) => {
            let bytes = open(seal, &file, &sealed)?;
            let bytes = Bytes::from_owner(Giving { bytes, _turn: turn });
            let mut answer = shown(kind.unwrap_or(ANY), Body::from(bytes));
            // A browser never opens one, but saves it under this name.
            if let Some(name) = name {
                let to_save = to_save(&name).parse()?;
                answer.headers_mut().insert(CONTENT_DISPOSITION, to_save);
            }
            Ok(answer)
        }
        Err(why) => {
            eprintln!("problem: {why:#}");
            Ok(StatusCode::SERVICE_UNAVAILABLE.into_response())
        }
    }
}

fn to_save(name: &str) -> String {
    let name: String = safe_name(name)
        .bytes()
        .map(
            |byte| match byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) {
                true => char::from(byte).to_string(),
                false => format!("%{byte:02X}"),
            },
        )
        .collect();
    format!("attachment; filename*=UTF-8''{name}")
}

/// Gives its turn back once all of it is sent.
struct Giving {
    bytes: Vec<u8>,
    _turn: Option<OwnedSemaphorePermit>,
}

impl AsRef<[u8]> for Giving {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

fn place(file: &str) -> String {
    format!("picture {file}")
}

pub fn open(seal: &Seal, file: &str, sealed: &Bytes) -> Result<Vec<u8>> {
    seal.open(&place(file), sealed)
}

/// What goes with a message.
pub struct Along {
    pub file: String,
    pub version: String,
    size: u64,
    dots: Option<(u32, u32)>,
    until: Option<i64>,
}

impl Along {
    pub fn find(db: &Connection, chat: i64, at: u64) -> Result<Option<Self>> {
        let there = "SELECT file, version, size, wide, high, until FROM message_files
             WHERE chat = ?1 AND at = ?2";
        let mut there = db.prepare_cached(there)?;
        let there = there.query_row(params![chat, at as i64], |row| {
            let (wide, high): (Option<u32>, Option<u32>) = (row.get(3)?, row.get(4)?);
            Ok(Self {
                file: row.get(0)?,
                version: row.get(1)?,
                size: whole(row, 2)?,
                dots: wide.zip(high),
                until: row.get(5)?,
            })
        });
        Ok(there.optional()?)
    }

    pub fn picture(&self) -> Option<Picture> {
        let (wide, high) = self.dots?;
        let version = self.version.clone();
        Some(Picture {
            version,
            wide,
            high,
        })
    }

    pub fn attached(&self, name: Option<String>) -> Option<Attached> {
        Some(Attached {
            version: self.version.clone(),
            name: name?,
            size: self.size,
            until: self.until?,
        })
    }
}

/// Whether it's theirs, and still waits for its message.
pub fn waits(db: &Connection, me: &str, version: &str) -> Result<bool> {
    let waits = "SELECT 1 FROM message_files JOIN leaving USING (file)
        WHERE version = ?1 AND person = ?2 AND at IS NULL AND after > ?3";
    Ok(db
        .prepare_cached(waits)?
        .exists(params![version, me, now()?])?)
}

pub fn put_in(db: &Connection, chat: i64, at: u64, version: &str) -> Result<()> {
    let (file, picture): (String, bool) = db.query_row(
        "UPDATE message_files SET chat = ?2, at = ?3,
             until = CASE WHEN wide IS NULL THEN ?4 END
         WHERE version = ?1 RETURNING file, until IS NULL",
        params![version, chat, at as i64, now()? + FILE_STAYS],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    match picture {
        true => db.execute("DELETE FROM leaving WHERE file = ?1", [file])?,
        false => db.execute(
            "UPDATE leaving SET after = (SELECT until FROM message_files WHERE file = ?1)
             WHERE file = ?1",
            [file],
        )?,
    };
    Ok(())
}

impl Store {
    /// Written down before it's in the bucket, so one that never gets in a message is
    /// deleted too. Says why when there is no room.
    async fn book_in_message(&self, new: Books) -> Result<Option<String>> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(why) = no_room(&space(&turn, &new.me)?, 0, new.kept) {
                return Ok(Some(why));
            }
            turn.execute(
                "INSERT INTO leaving (file, after) VALUES (?1, ?2)",
                params![new.file, now()? + NEVER_CAME],
            )?;
            turn.execute(
                "INSERT INTO files (file, person, what, size) VALUES (?1, ?2, 'messages', ?3)",
                params![new.file, new.me, i64::try_from(new.kept)?],
            )?;
            let (wide, high) = new.dots.unzip();
            turn.execute(
                "INSERT INTO message_files (version, file, person, size, wide, high)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    new.version,
                    new.file,
                    new.me,
                    i64::try_from(new.size)?,
                    wide,
                    high
                ],
            )?;
            turn.commit()?;
            Ok(None)
        })
        .await
    }

    /// Where it is, and what a file is called.
    async fn file_in(
        &self,
        seal: Arc<Seal>,
        me: String,
        friend: String,
        version: String,
    ) -> Result<Option<(String, Option<String>)>> {
        self.with(move |db| {
            if !may_read(db, &me, &friend)? {
                return Ok(None);
            }
            let Some(chat) = chat_of(db, &me, &friend)? else {
                return Ok(None);
            };
            let file = "SELECT file, at FROM message_files WHERE version = ?1 AND chat = ?2
                AND (until IS NULL OR until > ?3)";
            let file = db.query_row(file, params![version, chat, now()?], |row| {
                Ok((row.get(0)?, whole(row, 1)?))
            });
            let Some((file, at)) = file.optional()? else {
                return Ok(None);
            };
            let message = find(db, chat, at)?;
            let said = message.map(|message| message.said(&seal)).transpose()?;
            Ok(Some((file, said.flatten().and_then(|said| said.file))))
        })
        .await
    }
}
