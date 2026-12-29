use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::app::Astral;
use crate::devices::Visitor;
use crate::problem::Problem;
use crate::store::{Person, Session};

/// Whoever is signed in, at a computer or in a browser. What asks for one is the same for
/// both.
pub trait Someone: FromRequestParts<Arc<Astral>, Rejection = Response> + Send + 'static {
    fn person(self) -> Person;
}

impl Someone for Session {
    fn person(self) -> Person {
        self.person
    }
}

impl Someone for Visitor {
    fn person(self) -> Person {
        self.person
    }
}

// The one place that says who is asking. A route that takes a `Session` can't
// be reached without a key.
impl FromRequestParts<Arc<Astral>> for Session {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, astral: &Arc<Astral>) -> Result<Self, Response> {
        let nobody = || StatusCode::UNAUTHORIZED.into_response();
        let key = key(&parts.headers).ok_or_else(nobody)?;
        let session = astral.store.whose(key).await;
        session
            .map_err(|error| Problem::from(error).into_response())?
            .ok_or_else(nobody)
    }
}

fn key(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}
