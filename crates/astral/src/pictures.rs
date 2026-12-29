use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::response::{IntoResponse, Response};
use bucket::Bucket;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use shared::{BANNER, Edited, LARGEST_PICTURE, PICTURE, Thing, picture_type};
use tokio::sync::{Notify, Semaphore};
use tokio::task::spawn_blocking;
use tokio::time::timeout;
use ulid::Ulid;

use crate::app::Astral;
use crate::person::Someone;
use crate::problem::Problem;
use crate::profile::{SHOWN, fill};
use crate::remake::{Made, remake};
use crate::space::{no_room, space};
use crate::store::{Store, now, whole};

pub(crate) const PICTURE_DOTS: u32 = 1024;
pub(crate) const BANNER_DOTS: u32 = 2048;
const LARGEST_WORN: u64 = 2 * 1024 * 1024;
// Each can hold a whole picture in memory while it arrives.
const ARRIVING: usize = 4;
// Files can come slowly, and shouldn't hold up pictures.
const FILES: usize = 4;
// Each is in memory until its last byte is out.
const GIVING: usize = 8;
const TIDY_AGAIN: Duration = Duration::from_secs(60 * 60);
// Far longer than putting one up can take.
pub const NEVER_CAME: i64 = 60 * 60;
// A version never changes, and only the person asking may keep it.
const KEEP: &str = "private, max-age=31536000, immutable";

pub struct Pictures {
    pub bucket: Option<Bucket>,
    arriving: Semaphore,
    pub files: Semaphore,
    pub giving: Arc<Semaphore>,
    // A big photo takes a lot of memory for a moment.
    making: Semaphore,
    pub left: Notify,
}

impl Pictures {
    pub fn new(bucket: Option<Bucket>) -> Self {
        Self {
            bucket,
            arriving: Semaphore::new(ARRIVING),
            files: Semaphore::new(FILES),
            giving: Arc::new(Semaphore::new(GIVING)),
            making: Semaphore::new(1),
            left: Notify::new(),
        }
    }

    /// Takes what someone sends and makes a picture of it that fits in a square of `most`.
    pub async fn make(&self, body: Body, most: u32, largest: u64) -> Result<Result<Made, NotMade>> {
        let given = {
            let _turn = self.arriving.acquire().await?;
            to_bytes(body, LARGEST_PICTURE as usize).await
        };
        let Ok(given) = given else {
            return Ok(Err(NotMade::TooLarge));
        };
        let _turn = self.making.acquire().await?;
        let made = spawn_blocking(move || remake(&given, most, largest as usize));
        Ok(made.await?.map_err(NotMade::Wrong))
    }

    /// A picture just left a profile or a message, so its file can go.
    pub fn tidy_soon(&self) {
        self.left.notify_one();
    }
}

pub enum NotMade {
    TooLarge,
    /// Why, in words to show.
    Wrong(String),
}

/// Puts a picture on someone's own profile. The body is the file itself.
pub async fn put<S: Someone>(
    State(astral): State<Arc<Astral>>,
    someone: S,
    Path(what): Path<String>,
    body: Body,
) -> Result<Result<Json<Edited>, StatusCode>, Problem> {
    let Some(thing) = Thing::called(&what).filter(|thing| thing.takes_picture()) else {
        return Ok(Err(StatusCode::NOT_FOUND));
    };
    let pictures = &astral.pictures;
    let Some(bucket) = &pictures.bucket else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let (most, largest) = match thing.word {
        PICTURE => (PICTURE_DOTS, LARGEST_PICTURE),
        BANNER => (BANNER_DOTS, LARGEST_PICTURE),
        // A whole list of friends shows these at once.
        _ => (PICTURE_DOTS, LARGEST_WORN),
    };
    let made = match pictures.make(body, most, largest).await? {
        Ok(made) => made,
        Err(NotMade::TooLarge) => return Ok(Err(StatusCode::PAYLOAD_TOO_LARGE)),
        Err(NotMade::Wrong(why)) => return Ok(Ok(Json(Edited::Wrong { why }))),
    };

    let me = someone.person().id;
    let version = format!("{}.{}", Ulid::generate(), made.ends);
    let file = format!("{me}/{version}");
    let size = made.bytes.len() as u64;
    let booked = astral.store.book(me.clone(), thing, file.clone(), size);
    if let Some(why) = booked.await? {
        return Ok(Ok(Json(Edited::Wrong { why })));
    }
    if let Err(why) = bucket.put(&file, made.bytes).await {
        eprintln!("problem: {why:#}");
        astral.store.measured(file, 0).await?;
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    }
    let hang = astral
        .store
        .hang(me.clone(), thing, (version, file), thing.starts_shown());
    hang.await?;
    pictures.tidy_soon();
    astral.news.about(&me);
    Ok(Ok(Json(Edited::Done)))
}

/// The same for one that didn't come from its owner's computer, or why there's no room.
/// Without a bucket it's only written down, to try something on a copy.
pub(crate) async fn hang_up(
    store: &Store,
    bucket: Option<&Bucket>,
    me: String,
    thing: &'static Thing,
    made: Made,
    everyone: bool,
) -> Result<Result<(), String>> {
    let version = format!("{}.{}", Ulid::generate(), made.ends);
    let file = format!("{me}/{version}");
    let size = made.bytes.len() as u64;
    if let Some(why) = store.book(me.clone(), thing, file.clone(), size).await? {
        return Ok(Err(why));
    }
    if let Some(bucket) = bucket
        && let Err(why) = bucket.put(&file, made.bytes).await
    {
        store.measured(file, 0).await?;
        return Err(why);
    }
    store.hang(me, thing, (version, file), everyone).await?;
    Ok(Ok(()))
}

/// Not there and not shown to whoever asks get the same answer.
pub async fn get<S: Someone>(
    State(astral): State<Arc<Astral>>,
    someone: S,
    Path((person, version)): Path<(String, String)>,
) -> Result<Response, Problem> {
    let me = someone.person().id;
    let sees = astral.store.sees(me, person.clone(), version.clone());
    if !sees.await? {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    give(&astral, &person, &version).await
}

/// A picture on someone's profile, for whoever may see it.
pub async fn give(astral: &Astral, person: &str, version: &str) -> Result<Response, Problem> {
    let Some(kind) = picture_type(version) else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let Some(bucket) = &astral.pictures.bucket else {
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    };
    Ok(match bucket.get(&format!("{person}/{version}")).await {
        Ok(Some(found)) => shown(kind, Body::from_stream(found.bytes_stream())),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(why) => {
            eprintln!("problem: {why:#}");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    })
}

pub fn shown(kind: &'static str, picture: Body) -> Response {
    let headers = [
        (CONTENT_TYPE, kind),
        (CACHE_CONTROL, KEEP),
        (X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (headers, picture).into_response()
}

/// Deletes the files of pictures that left, right away and again until it works.
pub async fn keep_tidy(astral: Arc<Astral>) {
    let store = &astral.store;
    loop {
        let mut all = vec![store.forget_notes().await];
        if let Some(bucket) = &astral.pictures.bucket {
            all.push(measure(store, bucket).await);
            all.push(tidy(store, bucket).await);
        }
        for why in all.into_iter().filter_map(Result::err) {
            eprintln!("problem: {why:#}");
        }
        let _ = timeout(TIDY_AGAIN, astral.pictures.left.notified()).await;
    }
}

/// How big the pictures are that came before that was written down.
async fn measure(store: &Store, bucket: &Bucket) -> Result<()> {
    for file in store.unmeasured().await? {
        let size = match bucket.get(&file).await? {
            Some(there) => there.content_length().context("a picture has no size")?,
            None => 0,
        };
        store.measured(file, size).await?;
    }
    Ok(())
}

async fn tidy(store: &Store, bucket: &Bucket) -> Result<()> {
    for file in store.leaving().await? {
        bucket.delete(&file).await?;
        store.gone(file).await?;
    }
    Ok(())
}

impl Store {
    /// Written down before it's in the bucket, so two at once can't both get the last of
    /// the room, and one that never gets on a profile is deleted too. Says why when there
    /// is no room.
    async fn book(
        &self,
        me: String,
        thing: &'static Thing,
        file: String,
        size: u64,
    ) -> Result<Option<String>> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let now_there = turn.query_row(
                "SELECT coalesce(size, 0) FROM files
                 JOIN profile ON files.file = profile.person || '/' || profile.text
                 WHERE profile.person = ?1 AND profile.what = ?2",
                [&me, thing.word],
                |row| whole(row, 0),
            );
            let now_there = now_there.optional()?.unwrap_or(0);
            if let Some(why) = no_room(&space(&turn, &me)?, now_there, size) {
                return Ok(Some(why));
            }
            turn.execute(
                "INSERT INTO leaving (file, after) VALUES (?1, ?2)",
                params![file, now()? + NEVER_CAME],
            )?;
            turn.execute(
                "INSERT INTO files (file, person, what, size) VALUES (?1, ?2, ?3, ?4)",
                params![file, me, thing.word, i64::try_from(size)?],
            )?;
            turn.commit()?;
            Ok(None)
        })
        .await
    }

    async fn unmeasured(&self) -> Result<Vec<String>> {
        self.with(|db| {
            let mut rows = db.prepare_cached("SELECT file FROM files WHERE size IS NULL")?;
            let files = rows.query_map([], |row| row.get(0))?;
            Ok(files.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    pub async fn measured(&self, file: String, size: u64) -> Result<()> {
        self.with(move |db| {
            let measured = "UPDATE files SET size = ?2 WHERE file = ?1";
            db.execute(measured, params![file, i64::try_from(size)?])?;
            Ok(())
        })
        .await
    }

    async fn hang(
        &self,
        me: String,
        thing: &'static Thing,
        (version, file): (String, String),
        everyone: bool,
    ) -> Result<()> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            turn.execute("DELETE FROM leaving WHERE file = ?1", [&file])?;
            fill(&turn, &me, thing.word, &version, None, everyone)?;
            Ok(turn.commit()?)
        })
        .await
    }

    async fn sees(&self, me: String, person: String, version: String) -> Result<bool> {
        self.with(move |db| {
            let mut sees = db.prepare_cached(&format!(
                "SELECT 1 FROM profile WHERE person = ?1 AND text = ?3
                 AND what IN ('picture', 'banner', 'nameplate', 'decoration', 'frame')
                 AND (?1 = ?2 OR (
                     EXISTS (SELECT 1 FROM friends WHERE person = ?1 AND friend = ?2)
                     AND {SHOWN}))"
            ))?;
            Ok(sees.exists([&person, &me, &version])?)
        })
        .await
    }

    async fn leaving(&self) -> Result<Vec<String>> {
        self.with(|db| {
            let mut rows = db.prepare_cached("SELECT file FROM leaving WHERE after <= ?1")?;
            let files = rows.query_map([now()?], |row| row.get(0))?;
            Ok(files.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    async fn gone(&self, file: String) -> Result<()> {
        self.with(move |db| {
            let turn = db.transaction()?;
            // One in a message stays there, to say what it was.
            let waited = "DELETE FROM message_files WHERE file = ?1 AND at IS NULL";
            turn.execute(waited, [&file])?;
            for from in ["leaving", "files", "wallpapers"] {
                turn.execute(&format!("DELETE FROM {from} WHERE file = ?1"), [&file])?;
            }
            Ok(turn.commit()?)
        })
        .await
    }
}
