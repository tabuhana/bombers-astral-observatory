//! What the website wears: the theme that is worn everywhere, or one that was picked in it.

use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use shared::{Theme, WORN, good_theme_key};

use crate::app::Astral;
use crate::devices::Visitor;
use crate::problem::Problem;
use crate::store::Store;

const LONGEST_OWN: usize = 40;

#[derive(Serialize)]
pub struct Look {
    worn: Option<Theme>,
    themes: Vec<Named>,
}

#[derive(Serialize)]
struct Named {
    key: String,
    name: String,
    mark: String,
}

pub async fn look(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
) -> Result<Result<Json<Look>, StatusCode>, Problem> {
    let Some(seal) = astral.messages.seal() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let me = visitor.person.id;
    let read = |key: &str| {
        astral
            .store
            .theme(seal.clone(), me.clone(), key.to_string())
    };
    let mut look = Look {
        worn: read(WORN).await?,
        themes: Vec::new(),
    };
    for entry in astral.store.themes(me.clone()).await?.themes {
        let Some(theme) = read(&entry.key).await? else {
            continue;
        };
        let name = theme.words.get("name").and_then(Value::as_str);
        look.themes.push(Named {
            name: name.unwrap_or_default().to_string(),
            key: entry.key,
            mark: theme.mark,
        });
    }
    Ok(Ok(Json(look)))
}

pub async fn theme(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Path(key): Path<String>,
) -> Result<Result<Json<Theme>, StatusCode>, Problem> {
    let Some(seal) = astral.messages.seal() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let theme = astral.store.theme(seal.clone(), visitor.person.id, key);
    Ok(theme.await?.map(Json).ok_or(StatusCode::NOT_FOUND))
}

#[derive(Deserialize)]
pub struct Own {
    own: String,
}

/// The theme this browser wears itself. Empty is the same as everywhere.
pub async fn own(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Json(Own { own }): Json<Own>,
) -> Result<StatusCode, Problem> {
    let fits =
        |letter: u8| letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == b'-';
    let theirs = own.strip_prefix("own-");
    if own.len() > LONGEST_OWN
        || !own.bytes().all(fits)
        || theirs.is_some_and(|key| !good_theme_key(key))
    {
        return Ok(StatusCode::BAD_REQUEST);
    }
    Ok(match astral.store.wears_own(visitor.id, own).await? {
        true => StatusCode::NO_CONTENT,
        false => StatusCode::NOT_FOUND,
    })
}

impl Store {
    /// False when it's a theme of theirs that isn't there any more.
    async fn wears_own(&self, device: String, own: String) -> Result<bool> {
        self.with(move |db| {
            let wears = "UPDATE sessions SET own = ?2 WHERE id = ?1
                AND (?2 NOT LIKE 'own-%' OR EXISTS (
                    SELECT 1 FROM themes WHERE themes.person = sessions.person
                    AND mark IS NOT NULL AND 'own-' || themes.key = ?2))";
            Ok(db.execute(wears, [device, own])? > 0)
        })
        .await
    }
}
