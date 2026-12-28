//! What someone is signed in on, and letting a phone in from one of their computers.

use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use rusqlite::{OptionalExtension, Row, params};
use shared::{
    Device, Digits, FromAstral, Kind, LetIn, PhoneCode, SignedIn, fingerprint, new_secret,
};

use crate::app::Astral;
use crate::pages::Happened;
use crate::problem::Problem;
use crate::store::{Person, Session, Store, now};

const DAY: i64 = 24 * 60 * 60;
/// A browser that stays signed in, without being used.
const STAYS: i64 = 180 * DAY;
/// One that doesn't, in any case.
const AT_MOST: i64 = DAY / 2;

/// Someone, in a browser. It can do far less than a `Session`.
#[derive(Debug, Clone)]
pub struct Visitor {
    pub person: Person,
    /// The id of the browser.
    pub id: String,
    pub device: Device,
    /// When it ends in any case, in seconds since 1970.
    pub until: Option<i64>,
    /// The theme it wears itself.
    pub own: String,
}

pub async fn list(
    State(astral): State<Arc<Astral>>,
    session: Session,
) -> Result<Json<Vec<SignedIn>>, Problem> {
    let devices = astral.store.devices(session.person.id, session.device);
    Ok(Json(devices.await?))
}

/// Says whether it was still there.
pub async fn sign_out(
    State(astral): State<Arc<Astral>>,
    session: Session,
    Path(id): Path<String>,
) -> Result<Json<bool>, Problem> {
    Ok(Json(astral.sign_out(session.person.id, id).await?))
}

pub async fn show(
    State(astral): State<Arc<Astral>>,
    session: Session,
) -> Result<Result<Json<PhoneCode>, StatusCode>, Problem> {
    let Some(site) = &astral.site else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let (secret, until) = astral.codes.make(session.person.id, session.device)?;
    // A browser never sends what stands behind this sign.
    let address = format!("{}/#{secret}", site.origin);
    Ok(Ok(Json(PhoneCode { address, until })))
}

pub async fn hide(State(astral): State<Arc<Astral>>, session: Session) -> StatusCode {
    astral.codes.hide(&session.device);
    StatusCode::NO_CONTENT
}

pub async fn digits(
    State(astral): State<Arc<Astral>>,
    session: Session,
    Json(said): Json<Digits>,
) -> Json<LetIn> {
    let digits = said.digits.as_deref();
    Json(astral.codes.answer(&session.device, &said.asking, digits))
}

impl Astral {
    /// Its key and every open line of it are no good from here on.
    pub async fn sign_out(&self, person: String, id: String) -> Result<bool> {
        let gone = self.store.sign_out(person.clone(), id.clone()).await?;
        if gone {
            self.codes.hide(&id);
            self.pages.tell(Happened::SignedOut { device: id });
            self.news
                .send_to(&person, &FromAstral::Devices { new: None });
        }
        Ok(gone)
    }

    pub async fn let_in(&self, person: String, device: Device, stays: bool) -> Result<String> {
        let key = self.store.browser(person.clone(), device.clone(), stays);
        let key = key.await?;
        self.say_new(&person, device);
        Ok(key)
    }

    pub fn say_new(&self, person: &str, device: Device) {
        let new = Some(device);
        self.news.send_to(person, &FromAstral::Devices { new });
    }
}

pub fn device(row: &Row, name: usize, kind: usize) -> rusqlite::Result<Device> {
    let word: String = row.get(kind)?;
    Ok(Device {
        name: row.get(name)?,
        kind: Kind::called(&word).unwrap_or(Kind::Pc),
    })
}

impl Store {
    async fn devices(&self, person: String, here: String) -> Result<Vec<SignedIn>> {
        self.with(move |db| {
            let mut rows = db.prepare_cached(
                "SELECT id, device, kind, made, used, id = ?2 AS here FROM sessions
                 WHERE person = ?1 AND used + lasts >= ?3 AND (until IS NULL OR until > ?3)
                 ORDER BY here DESC, used DESC, id",
            )?;
            let devices = rows.query_map(params![person, here, now()?], |row| {
                Ok(SignedIn {
                    id: row.get(0)?,
                    device: device(row, 1, 2)?,
                    since: row.get(3)?,
                    used: row.get(4)?,
                    here: row.get(5)?,
                })
            })?;
            Ok(devices.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    async fn sign_out(&self, person: String, id: String) -> Result<bool> {
        self.with(move |db| {
            let out = "DELETE FROM sessions WHERE id = ?1 AND person = ?2";
            Ok(db.execute(out, [id, person])? > 0)
        })
        .await
    }

    async fn browser(&self, person: String, device: Device, stays: bool) -> Result<String> {
        let key = new_secret()?;
        let kept = fingerprint(&key);
        self.with(move |db| {
            let now = now()?;
            let until = (!stays).then_some(now + AT_MOST);
            db.execute(
                "INSERT INTO sessions (key, id, person, device, kind, made, used, lasts, until)
                 VALUES (?1, lower(hex(randomblob(8))), ?2, ?3, ?4, ?5, ?5, ?6, ?7)",
                params![
                    kept,
                    person,
                    device.name,
                    device.kind.word(),
                    now,
                    STAYS,
                    until
                ],
            )?;
            Ok(())
        })
        .await?;
        Ok(key)
    }

    /// Whose browser this is. Counts as using it.
    pub async fn visitor(&self, key: &str) -> Result<Option<Visitor>> {
        let key = fingerprint(key);
        self.with(move |db| {
            let visitor = db.query_row(
                "UPDATE sessions SET used = ?2
                 WHERE key = ?1 AND kind IN ('phone', 'browser')
                     AND used + lasts >= ?2 AND (until IS NULL OR until > ?2)
                 RETURNING person, (SELECT name FROM people WHERE people.id = person),
                     id, device, kind, until, own",
                params![key, now()?],
                |row| {
                    Ok(Visitor {
                        person: Person {
                            id: row.get(0)?,
                            name: row.get(1)?,
                        },
                        id: row.get(2)?,
                        device: device(row, 3, 4)?,
                        until: row.get(5)?,
                        own: row.get(6)?,
                    })
                },
            );
            Ok(visitor.optional()?)
        })
        .await
    }

    /// Counts as using it. False when that device was signed out.
    pub async fn still_on(&self, device: String) -> Result<bool> {
        self.with(move |db| {
            let used = "UPDATE sessions SET used = ?2
                WHERE id = ?1 AND (until IS NULL OR until > ?2)";
            Ok(db.execute(used, params![device, now()?])? > 0)
        })
        .await
    }
}
