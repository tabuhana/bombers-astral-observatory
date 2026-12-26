//! What admins see and decide, and who is one.

use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::{FromRequestParts, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use shared::{Decide, Decided, Everyone, Role, Someone, friend_code};

use crate::app::Astral;
use crate::problem::Problem;
use crate::space::LIMIT;
use crate::store::{Person, Session, Store, role, whole};

/// A route that takes one can't be reached by anyone else. It's looked up each time, so
/// whoever stops being one stops at once.
pub struct Admin(Session);

impl FromRequestParts<Arc<Astral>> for Admin {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, astral: &Arc<Astral>) -> Result<Self, Response> {
        let session = Session::from_request_parts(parts, astral).await?;
        match session.role {
            Role::None => Err(StatusCode::FORBIDDEN.into_response()),
            Role::Admin | Role::Owner => Ok(Self(session)),
        }
    }
}

pub async fn everyone(
    State(astral): State<Arc<Astral>>,
    _: Admin,
) -> Result<Json<Everyone>, Problem> {
    Ok(Json(astral.store.everyone().await?))
}

pub async fn decide(
    State(astral): State<Arc<Astral>>,
    Admin(session): Admin,
    Json(decide): Json<Decide>,
) -> Result<Json<Decided>, Problem> {
    if matches!(decide, Decide::Admin { .. }) && session.role != Role::Owner {
        return Ok(Json(Decided::OnlyOwner));
    }
    Ok(Json(astral.store.decide(decide).await?))
}

impl Store {
    /// Makes the person with this friend code the owner, in place of whoever was.
    pub async fn make_owner(&self, code: &str) -> Result<Option<Person>> {
        let Some(code) = friend_code(code) else {
            return Ok(None);
        };
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let owner = "SELECT id, name FROM people WHERE code = ?1";
            let owner = turn.query_row(owner, [code], |row| {
                Ok(Person {
                    id: row.get(0)?,
                    name: row.get(1)?,
                })
            });
            let Some(owner) = owner.optional()? else {
                return Ok(None);
            };
            turn.execute("UPDATE people SET role = NULL WHERE role = 'owner'", [])?;
            let make = "UPDATE people SET role = 'owner' WHERE id = ?1";
            turn.execute(make, [&owner.id])?;
            turn.commit()?;
            Ok(Some(owner))
        })
        .await
    }

    async fn everyone(&self) -> Result<Everyone> {
        self.with(|db| {
            let db = db.transaction()?;
            let limit = "SELECT number FROM settings WHERE what = 'space'";
            let limit = db.query_row(limit, [], |row| whole(row, 0))?;
            let mut rows = db.prepare(&format!(
                "SELECT id, name, joined, role,
                     (SELECT coalesce(sum(size), 0) FROM takes WHERE person = people.id), {LIMIT}
                 FROM people ORDER BY name COLLATE NOCASE, joined"
            ))?;
            let people = rows.query_map([], |row| {
                let limit: Option<i64> = row.get(5)?;
                Ok(Someone {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    joined: row.get(2)?,
                    role: role(row, 3)?,
                    used: whole(row, 4)?,
                    limit: limit.map(|limit| limit.max(0) as u64),
                })
            })?;
            let people = people.collect::<rusqlite::Result<_>>()?;
            Ok(Everyone { limit, people })
        })
        .await
    }

    async fn decide(&self, decide: Decide) -> Result<Decided> {
        self.with(move |db| {
            let changed = match decide {
                Decide::Admin { person, is } => db.execute(
                    "UPDATE people SET role = ?2 WHERE id = ?1 AND role IS NOT 'owner'",
                    params![person, is.then_some("admin")],
                )?,
                Decide::Limit { bytes } => db.execute(
                    "UPDATE settings SET number = ?1 WHERE what = 'space'",
                    [kept(bytes)],
                )?,
                Decide::LimitOf { person, bytes } => db.execute(
                    "UPDATE people SET space = ?2 WHERE id = ?1",
                    params![person, bytes.map(kept)],
                )?,
            };
            Ok(match changed {
                0 => Decided::Gone,
                _ => Decided::Done,
            })
        })
        .await
    }
}

fn kept(bytes: u64) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}
