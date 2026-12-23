use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use shared::{Back, Claim, SignedIn, Start, fingerprint};

use crate::app::Astral;
use crate::problem::Problem;
use crate::store::Person;

/// Someone Discord vouched for, until their `cup` comes for the key.
pub struct Waiting {
    person: Person,
    proof: String,
}

#[derive(Deserialize)]
pub struct FromDiscord {
    state: Option<String>,
    code: Option<String>,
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
        let late = "This sign-in ran out. Type cup on again.";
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
    let person = astral.store.welcome(account.id, account.name).await?;
    let proof = start.proof;
    astral.waiting.keep(Waiting { person, proof })
}

/// `cup` itself, so the key is never in a browser or an address.
pub async fn claim(
    State(astral): State<Arc<Astral>>,
    Json(claim): Json<Claim>,
) -> Result<Response, Problem> {
    let waiting = astral.waiting.take(&claim.code);
    let Some(waiting) = waiting.filter(|waiting| waiting.proof == fingerprint(&claim.secret))
    else {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    };
    let key = astral.store.sign_in(waiting.person.id).await?;
    let name = waiting.person.name;
    Ok(Json(SignedIn { key, name }).into_response())
}
