use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::StatusCode;
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::serve::ListenerExt;
use bucket::Bucket;
use shared::{
    ADMIN, CLAIM, CONNECT, FRIENDS, LIBRARY, MESSAGE_FILES, MESSAGE_PICTURES, PICTURES, PLACES,
    PROFILE, SIGN_IN, SPACE, STATUS, Start,
};
use tokio::net::TcpListener;
use tower_http::timeout::TimeoutLayer;

use crate::admin;
use crate::call::CallWaits;
use crate::calls::Calls;
use crate::connect::connect;
use crate::discord::Discord;
use crate::friends;
use crate::library::{self, Library};
use crate::limit::{Limit, limit};
use crate::lobbies::Lobbies;
use crate::lobby::Waits;
use crate::message_files;
use crate::messages::Messages;
use crate::news::News;
use crate::one_use::OneUse;
use crate::online::Online;
use crate::pictures::{self, Pictures};
use crate::places::{Places, look};
use crate::problem::Problem;
use crate::profile;
use crate::seal::Seal;
use crate::sign_in::{self, Waiting};
use crate::space;
use crate::store::Store;
use crate::straight::Joined;

const LONGEST: Duration = Duration::from_secs(30);
// A big one, over a slow line.
const LONGEST_PICTURE: Duration = Duration::from_secs(2 * 60);
const LONGEST_FILE: Duration = Duration::from_secs(10 * 60);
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
    pub(crate) pictures: Pictures,
    pub(crate) library: Library,
    pub(crate) lobbies: Lobbies,
    pub(crate) news: News,
    pub(crate) messages: Messages,
    pub(crate) joined: Joined,
    pub(crate) calls: Calls,
    /// The port of `keep_finding`, when there is one.
    pub(crate) finder: Option<u16>,
    pub(crate) pace: Pace,
}

/// How an open line is watched.
pub struct Pace {
    pub ping: Duration,
    /// Silent for this long is gone.
    pub gone: Duration,
    /// The same two for a line someone is in a lobby or a call over.
    pub ping_playing: Duration,
    pub gone_playing: Duration,
    /// How often the clock of the lobbies and the calls moves on.
    pub tick: Duration,
    pub waits: Waits,
    pub calls: CallWaits,
    /// How long the library's list is taken for the newest.
    pub list: Duration,
    /// How often being on counts as using the key.
    pub using: Duration,
    /// How long each message and each change to one has to wait, once there were many.
    pub change: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            ping: Duration::from_secs(25),
            gone: Duration::from_secs(60),
            ping_playing: Duration::from_secs(2),
            gone_playing: Duration::from_secs(5),
            tick: Duration::from_secs(1),
            waits: Waits {
                host: 10,
                seat: 2 * 60,
                invite: 60 * 60,
            },
            calls: CallWaits { ring: 30, back: 30 },
            list: Duration::from_secs(60),
            using: Duration::from_secs(24 * 60 * 60),
            change: Duration::from_millis(500),
        }
    }
}

impl Astral {
    pub fn new(store: Store, places: Places, discord: Discord) -> Self {
        let pace = Pace::default();
        Self {
            places,
            pictures: Pictures::new(None),
            library: Library::new(None),
            lobbies: Lobbies::new(store.clone(), pace.waits),
            news: News::default(),
            messages: Messages::new(None),
            joined: Joined::default(),
            calls: Calls::new(pace.calls),
            finder: None,
            store,
            discord,
            online: Online::default(),
            leaving: OneUse::new(AT_DISCORD),
            waiting: OneUse::new(FOR_CUP),
            limit: Limit::new(CALLS_A_MINUTE),
            pace,
        }
    }

    /// Without one there are no pictures.
    pub fn with_bucket(self, bucket: Option<Bucket>) -> Self {
        let pictures = Pictures::new(bucket);
        Self { pictures, ..self }
    }

    /// Without one there's no library.
    pub fn with_library(self, bucket: Option<Bucket>) -> Self {
        let library = Library::new(bucket);
        Self { library, ..self }
    }

    /// Without a key there are no messages.
    pub fn with_messages(self, seal: Option<Arc<Seal>>) -> Self {
        let messages = Messages::new(seal);
        Self { messages, ..self }
    }

    pub fn with_finder(self, finder: Option<u16>) -> Self {
        Self { finder, ..self }
    }

    pub fn with_pace(self, pace: Pace) -> Self {
        let lobbies = Lobbies::new(self.store.clone(), pace.waits);
        Self {
            calls: Calls::new(pace.calls),
            pace,
            lobbies,
            ..self
        }
    }

    pub fn with_limit(self, limit: Limit) -> Self {
        Self { limit, ..self }
    }

    pub fn is_online(&self, person: &str) -> bool {
        self.online.has(person)
    }
}

pub async fn serve(door: TcpListener, astral: Arc<Astral>) -> anyhow::Result<()> {
    // A move in a game is small, and shouldn't wait for more to send along with it.
    let door = door.tap_io(|line| {
        let _ = line.set_nodelay(true);
    });
    let app = routes(astral).into_make_service_with_connect_info::<SocketAddr>();
    Ok(axum::serve(door, app).await?)
}

fn routes(astral: Arc<Astral>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route(SIGN_IN, get(sign_in::start))
        .route("/sign-in/back", get(sign_in::back))
        .route(CLAIM, post(sign_in::claim))
        .route(CONNECT, get(connect))
        .route(FRIENDS, get(friends::list).post(friends::change))
        .route(STATUS, post(friends::status))
        .route(PLACES, post(look))
        .route(SPACE, get(space::mine))
        .route(ADMIN, get(admin::everyone).post(admin::decide))
        .route(LIBRARY, get(library::list))
        .route(&format!("{LIBRARY}/{{file}}"), get(library::file))
        .route(PROFILE, get(profile::mine).post(profile::edit))
        .route(&format!("{PROFILE}/{{friend}}"), get(profile::theirs))
        // An open line has already answered by the time this could cut it.
        .layer(within(LONGEST))
        .merge(
            Router::new()
                .route(&format!("{PICTURES}/{{what}}"), put(pictures::put))
                .route(
                    &format!("{PICTURES}/{{person}}/{{version}}"),
                    get(pictures::get),
                )
                .route(MESSAGE_PICTURES, put(message_files::put_picture))
                .layer(within(LONGEST_PICTURE)),
        )
        .merge(
            Router::new()
                .route(MESSAGE_FILES, put(message_files::put))
                .route(
                    &format!("{MESSAGE_FILES}/{{friend}}/{{version}}"),
                    get(message_files::get),
                )
                .layer(within(LONGEST_FILE)),
        )
        .layer(from_fn(to_the_end))
        .layer(DefaultBodyLimit::max(BIGGEST))
        .layer(from_fn_with_state(astral.clone(), limit))
        .with_state(astral)
}

/// Whoever asked can be gone halfway, and others may still have to be told.
async fn to_the_end(request: Request, next: Next) -> Response {
    match tokio::spawn(next.run(request)).await {
        Ok(answer) => answer,
        Err(broke) => {
            eprintln!("request: {broke}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn within(longest: Duration) -> TimeoutLayer {
    TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, longest)
}

async fn health(State(astral): State<Arc<Astral>>) -> Result<&'static str, Problem> {
    astral.store.check().await?;
    Ok("ok")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpStream;
    use tokio::sync::mpsc;
    use tokio::time::timeout;

    #[tokio::test]
    async fn what_was_asked_is_done_though_whoever_asked_is_gone() {
        let (says, mut said) = mpsc::unbounded_channel();
        let work = async move || {
            says.send("begun").unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
            says.send("done").unwrap();
        };
        let app = Router::new()
            .route("/", get(work))
            .layer(from_fn(to_the_end));
        let door = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut asks = TcpStream::connect(door.local_addr().unwrap())
            .await
            .unwrap();
        let serving = tokio::spawn(async move { axum::serve(door, app).await });
        let ask = b"GET / HTTP/1.1\r\nhost: astral\r\n\r\n";
        asks.write_all(ask).await.unwrap();
        assert_eq!(said.recv().await, Some("begun"));
        drop(asks);
        let done = timeout(Duration::from_secs(5), said.recv()).await;
        assert_eq!(done.unwrap(), Some("done"));
        serving.abort();
    }
}
