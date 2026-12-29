use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use shared::{Back, Claim, Claimed, Device, Kind, Start, fingerprint, good_name};

use crate::app::Astral;
use crate::discord::Account;
use crate::problem::Problem;

/// Someone Discord vouched for, until their `cup` comes for the key.
pub struct Waiting {
    account: Account,
    proof: String,
}

#[derive(Deserialize)]
pub struct FromDiscord {
    pub state: Option<String>,
    pub code: Option<String>,
}

/// The browser, sent by `cup`, on its way to Discord.
pub async fn start(
    State(astral): State<Arc<Astral>>,
    Query(start): Query<Start>,
) -> Result<Response, Problem> {
    if !start.makes_sense() {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    let state = astral.leaving.keep(start)?;
    Ok(Redirect::to(astral.discord.page(&state)?.as_str()).into_response())
}

/// The browser, sent back by Discord.
pub async fn back(
    State(astral): State<Arc<Astral>>,
    Query(from): Query<FromDiscord>,
) -> Result<Response, Problem> {
    let Some(start) = from.state.and_then(|state| astral.leaving.take(&state)) else {
        let late = "This sign-in ran out. Try again.";
        return Ok((StatusCode::BAD_REQUEST, late).into_response());
    };
    let port = start.port;
    let code = match from.code {
        Some(code) => match vouched(&astral, start, &code).await {
            Ok(code) => Some(code),
            Err(error) => {
                eprintln!("a sign-in failed: {error:#}");
                None
            }
        },
        None => None,
    };
    // Only ever to the computer that asked: the rest of the address isn't theirs to pick.
    let back = serde_urlencoded::to_string(Back { code })?;
    Ok(Redirect::to(&format!("http://127.0.0.1:{port}/?{back}")).into_response())
}

/// What `cup` trades for its key.
async fn vouched(astral: &Astral, start: Start, code: &str) -> Result<String> {
    let account = astral.discord.who(code).await?;
    let proof = start.proof;
    astral.waiting.keep(Waiting { account, proof })
}

/// `cup` itself, so the key is never in a browser or an address.
pub async fn claim(
    State(astral): State<Arc<Astral>>,
    Json(claim): Json<Claim>,
) -> Result<Response, Problem> {
    if claim.device.kind == Kind::Other {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    let waiting = astral.waiting.take(&claim.code);
    let Some(waiting) = waiting.filter(|waiting| waiting.proof == fingerprint(&claim.secret))
    else {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    };
    let discord = waiting.account.id.clone();
    let person = match (astral.store.find(discord.clone()).await?, claim.name) {
        (Some(person), _) => person,
        (None, Some(name)) => match good_name(&name) {
            Ok(name) => astral.store.join(discord, name).await?,
            Err(why) => return Ok((StatusCode::BAD_REQUEST, why).into_response()),
        },
        (None, None) => {
            let suggested = good_name(&waiting.account.name).ok();
            let code = astral.waiting.keep(waiting)?;
            return Ok(Json(Claimed::New { code, suggested }).into_response());
        }
    };
    let device = Device::new(&claim.device.name, claim.device.kind);
    let key = astral.store.sign_in(person.id.clone(), device.clone());
    let key = key.await?;
    astral.say_new(&person.id, device);
    Ok(Json(Claimed::SignedIn { key }).into_response())
}
