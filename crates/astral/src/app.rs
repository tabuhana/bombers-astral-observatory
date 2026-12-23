use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::routing::{get, post};
use shared::{CLAIM, CONNECT, FRIENDS, PLACES, PROFILE, SIGN_IN, STATUS, Start};
use tower_http::timeout::TimeoutLayer;

use crate::connect::connect;
use crate::discord::Discord;
use crate::friends;
use crate::limit::{Limit, limit};
use crate::one_use::OneUse;
use crate::online::Online;
use crate::places::{Places, look};
use crate::problem::Problem;
use crate::profile;
use crate::sign_in::{self, Waiting};
use crate::store::Store;

const LONGEST: Duration = Duration::from_secs(30);
const BIGGEST: usize = 16 * 1024;
const AT_DISCORD: Duration = Duration::from_secs(10 * 60);
// Long enough to think of a name.
const FOR_CUP: Duration = Duration::from_secs(10 * 60);
const CALLS_A_MINUTE: u32 = 60;

/// All that a request can reach.
pub struct Astral {
    pub(crate) store: Store,
    pub(crate) discord: Discord,
    pub(crate) online: Online,
    pub(crate) leaving: OneUse<Start>,
    pub(crate) waiting: OneUse<Waiting>,
    pub(crate) limit: Limit,
    pub(crate) places: Places,
    pub(crate) pace: Pace,
}

/// How an open line is watched.
pub struct Pace {
    pub ping: Duration,
    /// Silent for this long is gone.
    pub gone: Duration,
    /// How often being on counts as using the key.
    pub using: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            ping: Duration::from_secs(25),
            gone: Duration::from_secs(60),
            using: Duration::from_secs(24 * 60 * 60),
        }
    }
}

impl Astral {
    pub fn new(store: Store, places: Places, discord: Discord) -> Self {
        Self {
            places,
            store,
            discord,
            online: Online::default(),
            leaving: OneUse::new(AT_DISCORD),
            waiting: OneUse::new(FOR_CUP),
            limit: Limit::new(CALLS_A_MINUTE),
            pace: Pace::default(),
        }
    }

    pub fn with_pace(self, pace: Pace) -> Self {
        Self { pace, ..self }
    }

    pub fn with_limit(self, limit: Limit) -> Self {
        Self { limit, ..self }
    }

    pub fn is_online(&self, person: &str) -> bool {
        self.online.has(person)
    }
}

pub fn routes(astral: impl Into<Arc<Astral>>) -> Router {
    let astral = astral.into();
    Router::new()
        .route("/health", get(health))
        .route(SIGN_IN, get(sign_in::start))
        .route("/sign-in/back", get(sign_in::back))
        .route(CLAIM, post(sign_in::claim))
        .route(CONNECT, get(connect))
        .route(FRIENDS, get(friends::list).post(friends::change))
        .route(STATUS, post(friends::status))
        .route(PLACES, post(look))
        .route(PROFILE, get(profile::mine).post(profile::edit))
        .route(&format!("{PROFILE}/{{friend}}"), get(profile::theirs))
        // An open line has already answered by the time this could cut it.
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            LONGEST,
        ))
        .layer(DefaultBodyLimit::max(BIGGEST))
        .layer(from_fn_with_state(astral.clone(), limit))
        .with_state(astral)
}

async fn health(State(astral): State<Arc<Astral>>) -> Result<&'static str, Problem> {
    astral.store.check().await?;
    Ok("ok")
}
