//! Quick notes: put up from a phone, kept encrypted until one of their computers has them.
//! What one says never goes in the log.

use std::sync::Arc;

use anyhow::{Context, Result};
use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use shared::{LONGEST_NOTE, MOST_PHOTOS, QuickFile, QuickNote, good_note_id};
use tokio::time::{Duration, sleep};
use ulid::Ulid;

use crate::app::Astral;
use crate::devices::Visitor;
use crate::pages::Happened;
use crate::problem::Problem;
use crate::seal::Seal;
use crate::space::{no_room, space};
use crate::store::{Session, Store, millis, now, whole};

const DAY: i64 = 24 * 60 * 60;
/// One that came only halfway.
const HALFWAY: i64 = DAY;
/// How long it's known that one was fetched or taken back.
const KNOWN: i64 = 180 * DAY;
const MOST_ASKED: usize = 200;
const ODD: &str = "That note can't be understood.";
const EMPTY: &str = "There's nothing in that note.";
const TOO_LONG: &str = "That note is too long.";

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Now {
    Arriving,
    Waiting,
    Fetching,
    Fetched,
    TakenBack,
    Unknown,
}

/// In a SELECT from `quick_notes`, with the time in thousandths of a second as `?2`.
const NOW: &str = "CASE WHEN taken_back THEN 4 WHEN done IS NOT NULL THEN 3 WHEN NOT whole THEN 0
    WHEN held > ?2 THEN 2 ELSE 1 END";

fn now_from(number: u8) -> Now {
    match number {
        0 => Now::Arriving,
        1 => Now::Waiting,
        2 => Now::Fetching,
        3 => Now::Fetched,
        _ => Now::TakenBack,
    }
}

#[derive(Deserialize)]
pub struct New {
    made: i64,
    words: String,
    files: Vec<QuickFile>,
}

impl New {
    fn wrong(&self, id: &str) -> Option<&'static str> {
        let parts = self.files.iter().map(|file| &file.part);
        let twice = (parts.clone().enumerate())
            .any(|(at, part)| parts.clone().skip(at + 1).any(|other| other == part));
        if !good_note_id(id) || twice || !self.files.iter().all(QuickFile::makes_sense) {
            return Some(ODD);
        }
        if self.words.trim().is_empty() && self.files.is_empty() {
            return Some(EMPTY);
        }
        (self.words.chars().count() > LONGEST_NOTE).then_some(TOO_LONG)
    }
}

/// How far a note is, for the page that sends it.
#[derive(Debug, Serialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum Far {
    GoOn { missing: Vec<String> },
    Waiting,
    Fetched,
    TakenBack,
    Wrong { why: String },
}

type Went = Result<Result<Json<Far>, StatusCode>, Problem>;

/// Says a note, with the files that will follow. Saying it again changes nothing.
pub async fn begin(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Path(id): Path<String>,
    Json(new): Json<New>,
) -> Went {
    let Some(seal) = astral.messages.seal() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    if !new.files.is_empty() && astral.pictures.bucket.is_none() {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    }
    if let Some(why) = new.wrong(&id) {
        let why = why.to_string();
        return Ok(Ok(Json(Far::Wrong { why })));
    }
    let me = visitor.person.id.clone();
    let far = astral
        .store
        .begin_note(seal.clone(), visitor, id.clone(), new);
    let (far, is_new) = far.await?;
    if is_new && matches!(far, Far::Waiting) {
        astral.note_changed(&me, id, Now::Waiting);
    }
    Ok(Ok(Json(far)))
}

/// One file of it. The body is the file.
pub async fn put(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Path((id, part)): Path<(String, String)>,
    body: Body,
) -> Went {
    let Some((bucket, seal)) = astral.closed_bucket() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let me = visitor.person.id;
    let expected = astral.store.file_of_note(me.clone(), id.clone(), part);
    let Some(expected) = expected.await? else {
        return Ok(Err(StatusCode::NOT_FOUND));
    };
    if !expected.there {
        let _turn = astral.pictures.files.acquire().await?;
        let size = usize::try_from(expected.size)?;
        let Ok(bytes) = to_bytes(body, size).await else {
            return Ok(Err(StatusCode::PAYLOAD_TOO_LARGE));
        };
        if bytes.len() != size {
            return Ok(Err(StatusCode::BAD_REQUEST));
        }
        let sealed = seal.seal(&place(&expected.file), &bytes)?;
        drop(bytes);
        if let Err(why) = bucket.put(&expected.file, sealed).await {
            eprintln!("problem: {why:#}");
            return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
        }
    }
    let far = astral
        .store
        .file_came(me.clone(), id.clone(), expected.file);
    let Some(far) = far.await? else {
        // Taken back in the meantime.
        astral.pictures.tidy_soon();
        return Ok(Err(StatusCode::NOT_FOUND));
    };
    if !expected.there && matches!(far, Far::Waiting) {
        astral.note_changed(&me, id, Now::Waiting);
    }
    Ok(Ok(Json(far)))
}

#[derive(Serialize)]
pub struct Notes<One> {
    notes: Vec<One>,
}

#[derive(Serialize)]
pub struct Shown {
    id: String,
    made: i64,
    now: Now,
    words: String,
    files: Vec<String>,
}

/// What this browser sent and still waits.
pub async fn list(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
) -> Result<Result<Json<Notes<Shown>>, StatusCode>, Problem> {
    let Some(seal) = astral.messages.seal() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let notes = astral.store.notes_from(seal.clone(), visitor).await?;
    Ok(Ok(Json(Notes { notes })))
}

#[derive(Deserialize)]
pub struct Which {
    ids: Vec<String>,
}

#[derive(Serialize)]
pub struct Where {
    id: String,
    now: Now,
}

pub async fn where_are(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Json(which): Json<Which>,
) -> Result<Result<Json<Notes<Where>>, StatusCode>, Problem> {
    if which.ids.len() > MOST_ASKED {
        return Ok(Err(StatusCode::BAD_REQUEST));
    }
    let notes = astral.store.where_notes_are(visitor.person.id, which.ids);
    Ok(Ok(Json(Notes {
        notes: notes.await?,
    })))
}

#[derive(Serialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum Back {
    Gone,
    TooLate,
}

pub async fn take_back(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Path(id): Path<String>,
) -> Result<Json<Back>, Problem> {
    let me = visitor.person.id.clone();
    if !good_note_id(&id) {
        return Ok(Json(Back::Gone));
    }
    if !astral.store.take_note_back(visitor, id.clone()).await? {
        return Ok(Json(Back::TooLate));
    }
    astral.pictures.tidy_soon();
    astral.note_changed(&me, id, Now::TakenBack);
    Ok(Json(Back::Gone))
}

/// The next one, for this computer alone for a while.
pub async fn next(
    State(astral): State<Arc<Astral>>,
    session: Session,
) -> Result<Result<Json<Option<QuickNote>>, StatusCode>, Problem> {
    let Some(seal) = astral.messages.seal() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let (me, hold) = (session.person.id, astral.pace.hold);
    let next = astral
        .store
        .next_note(seal.clone(), me.clone(), session.device, hold);
    let next = next.await?;
    if let Some(note) = &next {
        astral.note_changed(&me, note.id.clone(), Now::Fetching);
        let (astral, id) = (astral.clone(), note.id.clone());
        tokio::spawn(async move { until_free(&astral, me, id).await });
    }
    Ok(Ok(Json(next)))
}

/// Another computer may have it if the one that began never says it's done.
async fn until_free(astral: &Astral, me: String, id: String) {
    loop {
        match astral.store.held_for(me.clone(), id.clone()).await {
            Ok(Some(left)) if !left.is_zero() => sleep(left).await,
            Ok(Some(_)) => return astral.note_changed(&me, id, Now::Waiting),
            _ => return,
        }
    }
}

/// A file of the note this computer is fetching.
pub async fn file(
    State(astral): State<Arc<Astral>>,
    session: Session,
    Path((id, part)): Path<(String, String)>,
) -> Result<Response, Problem> {
    let Some((bucket, seal)) = astral.closed_bucket() else {
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    };
    let held = (session.person.id, session.device, id, part);
    let file = astral.store.fetches(held, astral.pace.hold);
    let Some(file) = file.await? else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let _turn = astral.pictures.giving.clone().acquire_owned().await?;
    let found = match bucket.get(&file).await {
        Ok(Some(found)) => found.bytes().await.map_err(Into::into),
        Ok(None) => return Ok(StatusCode::GONE.into_response()),
        Err(why) => Err(why),
    };
    Ok(match found {
        Ok(sealed) => seal.open(&place(&file), &sealed)?.into_response(),
        Err(why) => {
            eprintln!("problem: {why:#}");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    })
}

/// It's saved on that computer, so it goes from here.
pub async fn got(
    State(astral): State<Arc<Astral>>,
    session: Session,
    Path(id): Path<String>,
) -> Result<Json<bool>, Problem> {
    let me = session.person.id;
    let got = astral
        .store
        .got_note(me.clone(), session.device, id.clone());
    let got = got.await?;
    if got {
        astral.pictures.tidy_soon();
        astral.note_changed(&me, id, Now::Fetched);
    }
    Ok(Json(got))
}

fn place(file: &str) -> String {
    format!("quick {file}")
}

fn place_of_words(me: &str, id: &str) -> String {
    format!("quick note {me} {id}")
}

impl Astral {
    fn note_changed(&self, me: &str, id: String, now: Now) {
        let person = me.to_string();
        self.pages.tell(Happened::Note { person, id, now });
        self.news.own(me);
    }
}

struct Expected {
    file: String,
    size: u64,
    there: bool,
}

/// None when it isn't there.
fn far(db: &Connection, me: &str, id: &str) -> Result<Option<Far>> {
    let there = "SELECT taken_back, done IS NOT NULL, whole FROM quick_notes
        WHERE person = ?1 AND id = ?2";
    let there = db.query_row(there, [me, id], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    });
    Ok(match there.optional()? {
        None => None,
        Some((true, _, _)) => Some(Far::TakenBack),
        Some((_, true, _)) => Some(Far::Fetched),
        Some((_, _, true)) => Some(Far::Waiting),
        Some((false, false, false)) => {
            let mut missing = db.prepare_cached(
                "SELECT part FROM quick_files
                 WHERE person = ?1 AND note = ?2 AND NOT there ORDER BY part",
            )?;
            let missing = missing.query_map([me, id], |row| row.get(0))?;
            let missing = missing.collect::<rusqlite::Result<_>>()?;
            Some(Far::GoOn { missing })
        }
    })
}

/// Once all of it came, it can be fetched, and stays until it is.
fn whole_now(db: &Connection, me: &str, id: &str) -> Result<()> {
    let whole = db.execute(
        "UPDATE quick_notes SET whole = 1 WHERE person = ?1 AND id = ?2 AND NOT EXISTS (
             SELECT 1 FROM quick_files WHERE person = ?1 AND note = ?2 AND NOT there)",
        [me, id],
    )?;
    if whole > 0 {
        db.execute(
            "DELETE FROM leaving WHERE file IN (
                 SELECT file FROM quick_files WHERE person = ?1 AND note = ?2)",
            [me, id],
        )?;
    }
    Ok(())
}

impl Store {
    /// The room for all of it is taken at once, so that one never stops halfway for that.
    /// Also says whether it's new here.
    async fn begin_note(
        &self,
        seal: Arc<Seal>,
        from: Visitor,
        id: String,
        new: New,
    ) -> Result<(Far, bool)> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let me = from.person.id;
            if let Some(far) = far(&turn, &me, &id)? {
                // The same phone, signed in again, is another device.
                let from_here = "UPDATE quick_notes SET device = ?3 WHERE person = ?1 AND id = ?2";
                turn.execute(from_here, [&me, &id, &from.id])?;
                turn.commit()?;
                return Ok((far, false));
            }
            let sealed = seal.seal(&place_of_words(&me, &id), new.words.as_bytes())?;
            let sizes = new.files.iter().map(|file| file.size + Seal::ADDS);
            let size = sizes.sum::<u64>() + sealed.len() as u64;
            if let Some(why) = no_room(&space(&turn, &me)?, 0, size) {
                return Ok((Far::Wrong { why }, false));
            }
            turn.execute(
                "INSERT INTO quick_notes (person, id, device, from_name, made, came, sealed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    me,
                    id,
                    from.id,
                    from.device.name,
                    new.made,
                    millis()?,
                    sealed
                ],
            )?;
            for file in &new.files {
                let name = format!("quick/{me}/{}", Ulid::generate());
                turn.execute(
                    "INSERT INTO quick_files (person, note, part, kind, size, file)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        me,
                        id,
                        file.part,
                        file.kind,
                        i64::try_from(file.size)?,
                        name
                    ],
                )?;
                turn.execute(
                    "INSERT INTO files (file, person, what, size)
                     VALUES (?1, ?2, 'quick notes', ?3)",
                    params![name, me, i64::try_from(file.size + Seal::ADDS)?],
                )?;
                // The note itself is gone by then.
                turn.execute(
                    "INSERT INTO leaving (file, after) VALUES (?1, ?2)",
                    params![name, now()? + 2 * HALFWAY],
                )?;
            }
            whole_now(&turn, &me, &id)?;
            let far = far(&turn, &me, &id)?.context("a note is gone at once")?;
            turn.commit()?;
            Ok((far, true))
        })
        .await
    }

    async fn file_of_note(&self, me: String, id: String, part: String) -> Result<Option<Expected>> {
        self.with(move |db| {
            let file = "SELECT file, size, there FROM quick_files
                WHERE person = ?1 AND note = ?2 AND part = ?3";
            let file = db.query_row(file, [me, id, part], |row| {
                Ok(Expected {
                    file: row.get(0)?,
                    size: whole(row, 1)?,
                    there: row.get(2)?,
                })
            });
            Ok(file.optional()?)
        })
        .await
    }

    async fn file_came(&self, me: String, id: String, file: String) -> Result<Option<Far>> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let came = "UPDATE quick_files SET there = 1 WHERE file = ?1";
            if turn.execute(came, [&file])? == 0 {
                // It may have come after its place was tidied.
                let go = "INSERT OR REPLACE INTO leaving (file, after) VALUES (?1, 0)";
                turn.execute(go, [&file])?;
                turn.commit()?;
                return Ok(None);
            }
            whole_now(&turn, &me, &id)?;
            let far = far(&turn, &me, &id)?;
            turn.commit()?;
            Ok(far)
        })
        .await
    }

    async fn notes_from(&self, seal: Arc<Seal>, from: Visitor) -> Result<Vec<Shown>> {
        self.with(move |db| {
            let me = from.person.id;
            let mut rows = db.prepare_cached(&format!(
                "SELECT id, made, {NOW}, sealed, (
                     SELECT group_concat(part) FROM quick_files
                     WHERE person = quick_notes.person AND note = id)
                 FROM quick_notes WHERE person = ?1 AND device = ?3 AND done IS NULL
                 ORDER BY came, id"
            ))?;
            let mut rows = rows.query(params![me, millis()?, from.id])?;
            let mut notes = Vec::new();
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let sealed: Vec<u8> = row.get(3)?;
                let words = seal.open(&place_of_words(&me, &id), &sealed)?;
                let files: Option<String> = row.get(4)?;
                let mut files: Vec<String> = files
                    .iter()
                    .flat_map(|files| files.split(','))
                    .map(str::to_string)
                    .collect();
                files.sort();
                notes.push(Shown {
                    id,
                    made: row.get(1)?,
                    now: now_from(row.get(2)?),
                    words: String::from_utf8(words)?,
                    files,
                });
            }
            Ok(notes)
        })
        .await
    }

    async fn where_notes_are(&self, me: String, ids: Vec<String>) -> Result<Vec<Where>> {
        self.with(move |db| {
            let mut now = db.prepare_cached(&format!(
                "SELECT {NOW} FROM quick_notes WHERE person = ?1 AND id = ?3"
            ))?;
            let time = millis()?;
            let mut notes = Vec::new();
            for id in ids {
                let now = now.query_row(params![me, time, id], |row| row.get(0));
                let now = now.optional()?.map_or(Now::Unknown, now_from);
                notes.push(Where { id, now });
            }
            Ok(notes)
        })
        .await
    }

    /// False once a computer has begun to fetch it. It's remembered even when it never came,
    /// as it may still be on its way.
    async fn take_note_back(&self, from: Visitor, id: String) -> Result<bool> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let me = from.person.id;
            let is = format!("SELECT {NOW} FROM quick_notes WHERE person = ?1 AND id = ?3");
            let is = turn.query_row(&is, params![me, millis()?, id], |row| row.get(0));
            let is = is.optional()?.map_or(Now::Unknown, now_from);
            if matches!(is, Now::Fetching | Now::Fetched) {
                return Ok(false);
            }
            turn.execute(
                "INSERT INTO quick_notes
                     (person, id, device, from_name, made, came, whole, done, taken_back)
                 VALUES (?1, ?2, ?3, '', 0, ?4, 1, ?5, 1)
                 ON CONFLICT DO UPDATE SET sealed = NULL, whole = 1, holder = NULL, held = NULL,
                     done = excluded.done, taken_back = 1",
                params![me, id, from.id, millis()?, now()?],
            )?;
            let files = "DELETE FROM quick_files WHERE person = ?1 AND note = ?2";
            turn.execute(files, [me, id])?;
            turn.commit()?;
            Ok(true)
        })
        .await
    }

    /// The oldest that no other computer has. The one this has comes first.
    async fn next_note(
        &self,
        seal: Arc<Seal>,
        me: String,
        holder: String,
        hold: Duration,
    ) -> Result<Option<QuickNote>> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let time = millis()?;
            let next = turn.query_row(
                "SELECT id, made, came, from_name, sealed FROM quick_notes
                 WHERE person = ?1 AND whole AND done IS NULL
                     AND (holder = ?2 OR held IS NULL OR held <= ?3)
                 ORDER BY holder IS ?2 DESC, came, id LIMIT 1",
                params![me, holder, time],
                |row| {
                    let note = QuickNote {
                        id: row.get(0)?,
                        made: row.get(1)?,
                        came: row.get(2)?,
                        from: row.get(3)?,
                        words: String::new(),
                        files: Vec::new(),
                    };
                    Ok((note, row.get::<_, Vec<u8>>(4)?))
                },
            );
            let Some((mut note, sealed)) = next.optional()? else {
                return Ok(None);
            };
            let words = seal.open(&place_of_words(&me, &note.id), &sealed)?;
            note.words = String::from_utf8(words)?;
            let mut files = Vec::with_capacity(MOST_PHOTOS + 1);
            {
                let mut rows = turn.prepare_cached(
                    "SELECT part, kind, size FROM quick_files
                     WHERE person = ?1 AND note = ?2 ORDER BY part",
                )?;
                let mut rows = rows.query([&me, &note.id])?;
                while let Some(row) = rows.next()? {
                    files.push(QuickFile {
                        part: row.get(0)?,
                        kind: row.get(1)?,
                        size: whole(row, 2)?,
                        file: None,
                    });
                }
            }
            note.files = files;
            turn.execute(
                "UPDATE quick_notes SET holder = ?3, held = ?4 WHERE person = ?1 AND id = ?2",
                params![me, note.id, holder, time + hold.as_millis() as i64],
            )?;
            turn.commit()?;
            Ok(Some(note))
        })
        .await
    }

    /// How long it's still for one computer alone. None when it isn't there to fetch.
    async fn held_for(&self, me: String, id: String) -> Result<Option<Duration>> {
        self.with(move |db| {
            let held = "SELECT held FROM quick_notes
                WHERE person = ?1 AND id = ?2 AND done IS NULL AND held IS NOT NULL";
            let held = db.query_row(held, [me, id], |row| row.get::<_, i64>(0));
            let now = millis()?;
            let held = held.optional()?;
            Ok(held.map(|held| Duration::from_millis((held - now).max(0) as u64)))
        })
        .await
    }

    /// A big one takes a while, so it's theirs for longer from here on.
    async fn fetches(
        &self,
        (me, holder, id, part): (String, String, String, String),
        hold: Duration,
    ) -> Result<Option<String>> {
        self.with(move |db| {
            let held = "UPDATE quick_notes SET held = ?4
                WHERE person = ?1 AND id = ?2 AND holder = ?3 AND done IS NULL";
            let until = millis()? + hold.as_millis() as i64;
            if db.execute(held, params![me, id, holder, until])? == 0 {
                return Ok(None);
            }
            let file = "SELECT file FROM quick_files
                WHERE person = ?1 AND note = ?2 AND part = ?3";
            let file = db.query_row(file, [me, id, part], |row| row.get(0));
            Ok(file.optional()?)
        })
        .await
    }

    async fn got_note(&self, me: String, holder: String, id: String) -> Result<bool> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let got = "UPDATE quick_notes SET done = coalesce(done, ?4), sealed = NULL
                WHERE person = ?1 AND id = ?2 AND holder = ?3";
            let got = turn.execute(got, params![me, id, holder, now()?])? > 0;
            if got {
                let gone = "DELETE FROM quick_files WHERE person = ?1 AND note = ?2";
                turn.execute(gone, [me, id])?;
            }
            turn.commit()?;
            Ok(got)
        })
        .await
    }

    /// How many can be fetched.
    pub async fn notes_waiting(&self, me: String) -> Result<u32> {
        self.with(move |db| {
            let waiting = "SELECT count(*) FROM quick_notes WHERE person = ?1 AND whole
                AND done IS NULL AND (held IS NULL OR held <= ?2)";
            Ok(db.query_row(waiting, params![me, millis()?], |row| row.get(0))?)
        })
        .await
    }

    /// Those that came only halfway, and what's left of those that were done with long ago.
    pub async fn forget_notes(&self) -> Result<()> {
        self.with(|db| {
            let forget = "DELETE FROM quick_notes WHERE done < ?1 OR NOT whole AND came < ?2";
            let halfway = millis()? - HALFWAY * 1000;
            db.execute(forget, params![now()? - KNOWN, halfway])?;
            Ok(())
        })
        .await
    }
}
