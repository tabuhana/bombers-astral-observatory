//! The pictures of someone's themes, in two sizes, by the fingerprint of what's in them. In
//! the bucket they are encrypted. One that no theme has any more is deleted.

use std::io::Cursor;
use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use image::ImageDecoder;
use image::codecs::jpeg::JpegDecoder;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use shared::{Uploaded, Wallpaper, fingerprint};
use ulid::Ulid;

use crate::app::Astral;
use crate::devices::Visitor;
use crate::pictures::{NEVER_CAME, shown};
use crate::problem::Problem;
use crate::space::{no_room, space};
use crate::store::{Session, Store, now, whole};
use crate::themes::may_have_wallpapers;

const JPEG: &str = "image/jpeg";
const NO_JPEG: &str = "That wallpaper is no JPEG that Astral takes.";
const TELLS: &str = "That wallpaper still says where or how it was taken.";
const TOO_BIG: &str = "That wallpaper is too big.";
const NOT_ON: &str = "Wallpapers stay on this computer until that is turned on.";

/// The most of one of the two copies.
struct Most {
    bytes: usize,
    wide: u32,
    high: u32,
}

/// None for a word that is neither.
fn most(which: &str) -> Option<Most> {
    match which {
        // A phone shows a strip of it, as high as itself.
        "small" => Some(Most {
            bytes: 1024 * 1024,
            wide: 2560,
            high: 1440,
        }),
        "large" => Some(Most {
            bytes: 4 * 1024 * 1024,
            wide: 3840,
            high: 3840,
        }),
        _ => None,
    }
}

fn wrong_with(bytes: &[u8], most: &Most) -> Option<&'static str> {
    let Ok(mut picture) = JpegDecoder::new(Cursor::new(bytes)) else {
        return Some(NO_JPEG);
    };
    let (wide, high) = picture.dimensions();
    if wide > most.wide || high > most.high {
        return Some(TOO_BIG);
    }
    match picture.exif_metadata() {
        Ok(None) => None,
        Ok(Some(_)) => Some(TELLS),
        Err(_) => Some(NO_JPEG),
    }
}

/// Takes one for a theme that is about to be changed. The body is the file.
pub async fn put(
    State(astral): State<Arc<Astral>>,
    session: Session,
    Path((key, which, mark)): Path<(String, String, String)>,
    body: Body,
) -> Result<Result<Json<Uploaded>, StatusCode>, Problem> {
    let Some(most) = most(&which) else {
        return Ok(Err(StatusCode::NOT_FOUND));
    };
    let Some((bucket, seal)) = astral.closed_bucket() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let _turn = astral.pictures.files.acquire().await?;
    let wrong = |why: &str| {
        let why = why.to_string();
        Ok(Ok(Json(Uploaded::Wrong { why })))
    };
    let Ok(bytes) = to_bytes(body, most.bytes).await else {
        return wrong(TOO_BIG);
    };
    if fingerprint(&bytes) != mark {
        return Ok(Err(StatusCode::BAD_REQUEST));
    }
    if let Some(why) = wrong_with(&bytes, &most) {
        return wrong(why);
    }
    let me = session.person.id;
    let file = format!("wallpapers/{me}/{}", Ulid::generate());
    let sealed = seal.seal(&place(&file), &bytes)?;
    drop(bytes);
    let books = Books {
        me: me.clone(),
        key,
        mark: mark.clone(),
        file: file.clone(),
        size: sealed.len() as u64,
    };
    if let Some(why) = astral.store.book_wallpaper(books).await? {
        return wrong(&why);
    }
    if let Err(why) = bucket.put(&file, sealed).await {
        eprintln!("problem: {why:#}");
        astral.store.measured(file, 0).await?;
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    }
    astral.store.wallpaper_is_there(file).await?;
    Ok(Ok(Json(Uploaded::Done { version: mark })))
}

/// For `cup`.
pub async fn get(
    State(astral): State<Arc<Astral>>,
    session: Session,
    Path(mark): Path<String>,
) -> Result<Response, Problem> {
    give(&astral, session.person.id, mark).await
}

/// For the website.
pub async fn visit(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Path(mark): Path<String>,
) -> Result<Response, Problem> {
    give(&astral, visitor.person.id, mark).await
}

async fn give(astral: &Astral, me: String, mark: String) -> Result<Response, Problem> {
    let Some(file) = astral.store.wallpaper(me, mark).await? else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let Some((bucket, seal)) = astral.closed_bucket() else {
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    };
    let found = match bucket.get(&file).await {
        Ok(Some(found)) => found.bytes().await.map_err(Into::into),
        Ok(None) => return Ok(StatusCode::NOT_FOUND.into_response()),
        Err(why) => Err(why),
    };
    Ok(match found {
        Ok(sealed) => shown(JPEG, Body::from(seal.open(&place(&file), &sealed)?)),
        Err(why) => {
            eprintln!("problem: {why:#}");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    })
}

fn place(file: &str) -> String {
    format!("wallpaper {file}")
}

/// Which of these Astral doesn't have.
pub fn missing(db: &Connection, me: &str, wallpaper: &Wallpaper) -> Result<Vec<String>> {
    let Wallpaper::There { small, large } = wallpaper else {
        return Ok(Vec::new());
    };
    let mut there = db.prepare_cached(
        "SELECT 1 FROM wallpapers WHERE person = ?1 AND mark = ?2 AND there
         AND NOT EXISTS (
             SELECT 1 FROM leaving WHERE leaving.file = wallpapers.file AND after <= ?3)",
    )?;
    let mut missing = Vec::new();
    for mark in [small, large] {
        if !there.exists(params![me, mark, now()?])? && !missing.contains(mark) {
            missing.push(mark.clone());
        }
    }
    Ok(missing)
}

const WORN_BY_ONE: &str = "EXISTS (
    SELECT 1 FROM themes WHERE themes.person = wallpapers.person
    AND wallpapers.mark IN (small, large))";

/// After a theme changed: its pictures stay, and those that no theme has any more go. One
/// that just came for a theme still has its time.
pub fn settle(db: &Connection, me: &str) -> Result<()> {
    let stay = format!(
        "DELETE FROM leaving WHERE file IN (
             SELECT file FROM wallpapers WHERE person = ?1 AND {WORN_BY_ONE})"
    );
    db.execute(&stay, [me])?;
    let go = format!(
        "INSERT OR IGNORE INTO leaving (file, after)
         SELECT file, 0 FROM wallpapers WHERE person = ?1 AND NOT {WORN_BY_ONE}"
    );
    db.execute(&go, [me])?;
    Ok(())
}

/// Also those that only just came.
pub fn none_waits(db: &Connection, me: &str) -> Result<()> {
    let go = "INSERT OR REPLACE INTO leaving (file, after)
        SELECT file, 0 FROM wallpapers WHERE person = ?1";
    db.execute(go, [me])?;
    Ok(())
}

struct Books {
    me: String,
    key: String,
    mark: String,
    file: String,
    size: u64,
}

impl Store {
    /// Written down before it's in the bucket. Says why when it can't be there.
    async fn book_wallpaper(&self, new: Books) -> Result<Option<String>> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if !may_have_wallpapers(&turn, &new.me)? {
                return Ok(Some(NOT_ON.to_string()));
            }
            // What this theme alone has now makes room for it.
            let now_there = turn.query_row(
                "SELECT coalesce(sum(files.size), 0) FROM wallpapers JOIN files USING (file)
                 WHERE wallpapers.person = ?1
                     AND EXISTS (SELECT 1 FROM themes WHERE person = ?1 AND key = ?2
                         AND mark IS NOT NULL AND wallpapers.mark IN (small, large))
                     AND NOT EXISTS (SELECT 1 FROM themes WHERE person = ?1 AND key <> ?2
                         AND wallpapers.mark IN (small, large))",
                [&new.me, &new.key],
                |row| whole(row, 0),
            )?;
            if let Some(why) = no_room(&space(&turn, &new.me)?, now_there, new.size) {
                return Ok(Some(why));
            }
            turn.execute(
                "INSERT OR REPLACE INTO leaving (file, after)
                 SELECT file, 0 FROM wallpapers WHERE person = ?1 AND mark = ?2",
                [&new.me, &new.mark],
            )?;
            turn.execute(
                "INSERT OR REPLACE INTO wallpapers (person, mark, file) VALUES (?1, ?2, ?3)",
                [&new.me, &new.mark, &new.file],
            )?;
            turn.execute(
                "INSERT INTO files (file, person, what, size) VALUES (?1, ?2, 'wallpapers', ?3)",
                params![new.file, new.me, i64::try_from(new.size)?],
            )?;
            turn.execute(
                "INSERT INTO leaving (file, after) VALUES (?1, ?2)",
                params![new.file, now()? + NEVER_CAME],
            )?;
            turn.commit()?;
            Ok(None)
        })
        .await
    }

    async fn wallpaper_is_there(&self, file: String) -> Result<()> {
        self.with(move |db| {
            db.execute("UPDATE wallpapers SET there = 1 WHERE file = ?1", [file])?;
            Ok(())
        })
        .await
    }

    async fn wallpaper(&self, me: String, mark: String) -> Result<Option<String>> {
        self.with(move |db| {
            let file = format!(
                "SELECT file FROM wallpapers WHERE person = ?1 AND mark = ?2 AND there
                 AND {WORN_BY_ONE}"
            );
            let file = db.query_row(&file, [me, mark], |row| row.get(0));
            Ok(file.optional()?)
        })
        .await
    }
}
