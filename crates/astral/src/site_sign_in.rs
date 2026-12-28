//! Signing a browser in: with a code that one of their computers shows, or with Discord.

use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{AppendHeaders, IntoResponse, Redirect, Response};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use shared::{Device, Kind, PICTURE, fingerprint, new_secret};

use crate::app::{AT_DISCORD, Astral};
use crate::codes::Turn;
use crate::devices::Visitor;
use crate::pictures::give;
use crate::problem::Problem;
use crate::sign_in::FromDiscord;
use crate::store::Store;
use crate::visit::{BEGUN, Cookie, KEY, begun, cookie, forget, key};

type Went = Result<Response, Problem>;

#[derive(Deserialize)]
pub struct Scanned {
    code: String,
}

#[derive(Serialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
enum Theirs {
    Theirs { name: String, picture: bool },
    Over,
}

/// Whose account it is, before anybody signs in to it.
pub async fn look(State(astral): State<Arc<Astral>>, Json(scanned): Json<Scanned>) -> Went {
    let theirs = match astral.codes.whose(&scanned.code) {
        Some(person) => astral.store.face(person).await?,
        None => None,
    };
    let theirs = theirs.map_or(Theirs::Over, |(name, picture)| Theirs::Theirs {
        name,
        picture: picture.is_some(),
    });
    Ok(Json(theirs).into_response())
}

pub async fn picture(State(astral): State<Arc<Astral>>, Json(scanned): Json<Scanned>) -> Went {
    let Some(person) = astral.codes.whose(&scanned.code) else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    match astral.store.face(person.clone()).await? {
        Some((_, Some(version))) => give(&astral, &person, &version).await,
        _ => Ok(StatusCode::NOT_FOUND.into_response()),
    }
}

#[derive(Deserialize)]
pub struct Take {
    code: String,
    device: Device,
}

#[derive(Serialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
enum Taken {
    Digits { digits: String, until: i64 },
    Over,
}

pub async fn take(State(astral): State<Arc<Astral>>, Json(take): Json<Take>) -> Went {
    if !take.device.kind.browses() {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    let device = Device::new(&take.device.name, take.device.kind);
    let Some(took) = astral.codes.take(&take.code, device)? else {
        return Ok(Json(Taken::Over).into_response());
    };
    astral.ask_for_digits(&took.person, &took.by);
    let lasts = astral.pace.code.as_secs() as i64;
    let said = Taken::Digits {
        digits: took.digits,
        until: took.until * 1000,
    };
    Ok((begun(&took.begun, lasts), Json(said)).into_response())
}

#[derive(Serialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
enum Waited {
    Waits,
    SignedIn,
    No,
    Over,
}

pub async fn wait(State(astral): State<Arc<Astral>>, headers: HeaderMap) -> Went {
    let Some(mine) = cookie(&headers, BEGUN) else {
        return Ok(Json(Waited::Over).into_response());
    };
    let says = match astral.codes.wait(mine, astral.pace.wait).await {
        Turn::Waits => Waited::Waits,
        Turn::No => Waited::No,
        Turn::Over => Waited::Over,
        Turn::In { person, device } => {
            let key = astral.enter(&headers, person, device, true).await?;
            return Ok((AppendHeaders(key), Json(Waited::SignedIn)).into_response());
        }
    };
    Ok(Json(says).into_response())
}

/// A browser on its way to Discord.
pub struct Begun {
    proof: String,
    stay: bool,
    device: Device,
}

#[derive(Deserialize)]
pub struct Start {
    stay: Option<String>,
    name: String,
    kind: Kind,
}

pub async fn start(State(astral): State<Arc<Astral>>, Query(start): Query<Start>) -> Went {
    let Some(site) = &astral.site else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    if !start.kind.browses() {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    let mine = new_secret()?;
    let state = astral.begun.keep(Begun {
        proof: fingerprint(&mine),
        stay: start.stay.as_deref() == Some("yes"),
        device: Device::new(&start.name, start.kind),
    })?;
    let there = Redirect::to(site.discord.page(&state)?.as_str());
    let lasts = AT_DISCORD.as_secs() as i64;
    Ok((begun(&mine, lasts), there).into_response())
}

/// Back from Discord. A browser that didn't begin it isn't signed in: whoever sent the
/// address would get that account, or give away their own.
pub async fn back(
    State(astral): State<Arc<Astral>>,
    headers: HeaderMap,
    Query(from): Query<FromDiscord>,
) -> Went {
    let not = |why: &str| Ok(Redirect::to(&format!("/?sign-in={why}")).into_response());
    let Some(site) = &astral.site else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let Some(began) = from.state.and_then(|state| astral.begun.take(&state)) else {
        return not("late");
    };
    let mine = cookie(&headers, BEGUN).map(fingerprint);
    if mine != Some(began.proof) {
        return not("elsewhere");
    }
    let Some(code) = from.code else {
        return not("no");
    };
    let account = match site.discord.who(&code).await {
        Ok(account) => account,
        Err(error) => {
            eprintln!("a sign-in failed: {error:#}");
            return not("failed");
        }
    };
    let Some(person) = astral.store.find(account.id).await? else {
        return not("nobody");
    };
    let key = astral.enter(&headers, person.id, began.device, began.stay);
    Ok((AppendHeaders(key.await?), Redirect::to("/")).into_response())
}

/// Also when nobody is signed in.
pub async fn sign_out(State(astral): State<Arc<Astral>>, headers: HeaderMap) -> Went {
    astral.leave_browser(&headers).await?;
    Ok((StatusCode::NO_CONTENT, forget(KEY)).into_response())
}

#[derive(Serialize)]
struct Me {
    id: String,
    name: String,
    picture: Option<String>,
    device: Here,
    stays: bool,
    own: String,
}

#[derive(Serialize)]
struct Here {
    id: String,
    #[serde(flatten)]
    device: Device,
}

pub async fn me(State(astral): State<Arc<Astral>>, headers: HeaderMap, visitor: Visitor) -> Went {
    let face = astral.store.face(visitor.person.id.clone()).await?;
    let stays = visitor.until.is_none();
    let me = Me {
        id: visitor.person.id,
        name: visitor.person.name,
        picture: face.and_then(|(_, picture)| picture),
        device: Here {
            id: visitor.id,
            device: visitor.device,
        },
        stays,
        own: visitor.own,
    };
    // Set anew every time, so a browser that is used never drops it.
    let again = cookie(&headers, KEY).map(|mine| key(mine, stays));
    Ok((again, Json(me)).into_response())
}

pub async fn my_picture(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Path(version): Path<String>,
) -> Went {
    let face = astral.store.face(visitor.person.id.clone()).await?;
    match face {
        Some((_, Some(now))) if now == version => give(&astral, &visitor.person.id, &version).await,
        _ => Ok(StatusCode::NOT_FOUND.into_response()),
    }
}

impl Astral {
    pub(crate) fn ask_for_digits(&self, person: &str, by: &str) {
        if let Some(ask) = self.codes.asking(by) {
            self.news.send_to_device(person, by, &ask);
        }
    }

    /// Whoever was signed in here before isn't any more.
    async fn enter(
        &self,
        headers: &HeaderMap,
        person: String,
        device: Device,
        stays: bool,
    ) -> Result<[(HeaderName, String); 2]> {
        self.leave_browser(headers).await?;
        let mine = self.let_in(person, device, stays).await?;
        let ([key], [begun]): (Cookie, Cookie) = (key(&mine, stays), forget(BEGUN));
        Ok([key, begun])
    }

    async fn leave_browser(&self, headers: &HeaderMap) -> Result<()> {
        let Some(mine) = cookie(headers, KEY) else {
            return Ok(());
        };
        if let Some(visitor) = self.store.visitor(mine).await? {
            self.sign_out(visitor.person.id, visitor.id).await?;
        }
        Ok(())
    }
}

impl Store {
    /// Someone's name, and the version of the picture on their profile.
    async fn face(&self, person: String) -> Result<Option<(String, Option<String>)>> {
        self.with(move |db| {
            let face = db.query_row(
                "SELECT name, (SELECT text FROM profile WHERE person = id AND what = ?2)
                 FROM people WHERE id = ?1",
                [person.as_str(), PICTURE],
                |row| Ok((row.get(0)?, row.get(1)?)),
            );
            Ok(face.optional()?)
        })
        .await
    }
}
