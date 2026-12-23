use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

/// Something went wrong on Astral's side. The details stay in its own log.
pub struct Problem(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for Problem {
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        eprintln!("problem: {:#}", self.0);
        let sorry = "Something went wrong on Astral's side.";
        (StatusCode::INTERNAL_SERVER_ERROR, sorry).into_response()
    }
}
