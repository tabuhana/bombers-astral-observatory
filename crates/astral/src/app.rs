use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::StatusCode;
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::serve::ListenerExt;
use axum::{Json, Router};
use bucket::Bucket;
use shared::{
    ADMIN, CLAIM, CONNECT, DEVICES, FRIENDS, GET, GOT, LIBRARY, MESSAGE_FILES, MESSAGE_PICTURES,
    OFFER, OLD, Old, PHONE_CODE, PHONE_DIGITS, PICTURES, PLACES, PROFILE, QUICK, SIGN_IN, SPACE,
    STATUS, Start, THEMES, WALLPAPERS,
};
use tokio::net::TcpListener;
use tower::ServiceExt;
use tower_http::timeout::TimeoutLayer;
use url::Url;

use crate::admin;
use crate::call::CallWaits;
use crate::calls::Calls;
use crate::codes::Codes;
use crate::connect::connect;
use crate::devices::{self, Visitor};
use crate::discord::Discord;
use crate::friends;
use crate::library::{self, Library};
use crate::limit::{Limit, at_home, limit, pictures_at_home};
use crate::lobbies::Lobbies;
use crate::lobby::Waits;
use crate::look;
use crate::message_files;
use crate::messages::{self, Messages};
use crate::news::News;
use crate::one_use::OneUse;
use crate::online::Online;
use crate::pages::{self, Pages};
use crate::pictures::{self, Pictures};
use crate::places::{Places, look};
use crate::problem::Problem;
use crate::profile;
use crate::quick;
use crate::seal::Seal;
use crate::sign_in::{self, Waiting};
use crate::site::{self, Site, guard};
use crate::site_sign_in::{self, Begun};
use crate::space;
use crate::store::{Session, Store};
use crate::straight::Joined;
use crate::themes;
use crate::wallpapers;

const LONGEST: Duration = Duration::from_secs(30);
// A big one, over a slow line.
const LONGEST_PICTURE: Duration = Duration::from_secs(2 * 60);
const LONGEST_FILE: Duration = Duration::from_secs(10 * 60);
const BIGGEST: usize = 16 * 1024;
// A theme or a note, however its letters are written.
const BIGGEST_WORDS: usize = 128 * 1024;
pub const AT_DISCORD: Duration = Duration::from_secs(10 * 60);
// Long enough to think of a name.
const FOR_CUP: Duration = Duration::from_secs(10 * 60);
const CALLS_A_MINUTE: u32 = 60;
const CALLS_AT_HOME: u32 = 600;
const PICTURES_AT_HOME: u32 = 1200;

/// All that a request can reach.
pub struct Astral {
    pub(crate) store: Store,
    pub(crate) discord: Discord,
    pub(crate) online: Online,
    pub(crate) leaving: OneUse<Start>,
    pub(crate) waiting: OneUse<Waiting>,
    pub(crate) limit: Limit,
    pub(crate) limit_at_home: Limit,
    /// For the pictures and files a page shows. Many come at once.
    pub(crate) limit_of_pictures: Limit,
    pub(crate) places: Places,
    pub(crate) pictures: Pictures,
    pub(crate) library: Library,
    pub(crate) lobbies: Lobbies,
    pub(crate) news: News,
    pub(crate) messages: Messages,
    pub(crate) joined: Joined,
    pub(crate) calls: Calls,
    pub(crate) codes: Codes,
    pub(crate) pages: Pages,
    /// Browsers that are at Discord.
    pub(crate) begun: OneUse<Begun>,
    pub(crate) site: Option<Site>,
    /// How everyone else reaches Astral.
    pub(crate) address: Option<Url>,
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
    /// How long a code for a phone is good.
    pub code: Duration,
    /// How long a phone waits for an answer before it asks again.
    pub wait: Duration,
    /// How long a quick note is for the computer that fetches it.
    pub hold: Duration,
    /// How long someone is still here after their page was closed.
    pub page_stays: Duration,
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
            code: Duration::from_secs(5 * 60),
            wait: Duration::from_secs(25),
            hold: Duration::from_secs(10 * 60),
            page_stays: Duration::from_secs(30),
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
            codes: Codes::new(pace.code),
            pages: Pages::default(),
            begun: OneUse::new(AT_DISCORD),
            site: None,
            address: None,
            finder: None,
            store,
            discord,
            online: Online::default(),
            leaving: OneUse::new(AT_DISCORD),
            waiting: OneUse::new(FOR_CUP),
            limit: Limit::new(CALLS_A_MINUTE),
            limit_at_home: Limit::new(CALLS_AT_HOME),
            limit_of_pictures: Limit::new(PICTURES_AT_HOME),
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

    /// Without one nobody comes over from the old Bombers.
    pub fn with_address(self, address: Url) -> Self {
        let address = Some(address);
        Self { address, ..self }
    }

    /// Without one there's no website.
    pub fn with_site(self, site: Option<Site>) -> Self {
        Self { site, ..self }
    }

    pub fn with_pace(self, pace: Pace) -> Self {
        let lobbies = Lobbies::new(self.store.clone(), pace.waits);
        Self {
            calls: Calls::new(pace.calls),
            codes: Codes::new(pace.code),
            pace,
            lobbies,
            ..self
        }
    }

    pub fn with_limit(self, limit: Limit) -> Self {
        Self { limit, ..self }
    }

    pub fn with_limit_at_home(self, limit_at_home: Limit) -> Self {
        Self {
            limit_at_home,
            ..self
        }
    }

    /// Where files are kept that are encrypted, and what with.
    pub(crate) fn closed_bucket(&self) -> Option<(&Bucket, &Arc<Seal>)> {
        self.pictures.bucket.as_ref().zip(self.messages.seal())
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
    let app = by_address(astral).into_make_service_with_connect_info::<SocketAddr>();
    Ok(axum::serve(door, app).await?)
}

/// The website has an address of its own. What `cup` uses isn't there, and the page isn't
/// at the other.
fn by_address(astral: Arc<Astral>) -> Router {
    let (cups, pages) = (routes(astral.clone()), site_routes(astral.clone()));
    Router::new().fallback(async move |request: Request| {
        let site = astral.site.as_ref();
        let asked = match site.is_some_and(|site| site.is_asked(&request)) {
            true => pages,
            false => cups,
        };
        asked.oneshot(request).await
    })
}

fn site_routes(astral: Arc<Astral>) -> Router {
    let words = DefaultBodyLimit::max(BIGGEST_WORDS);
    let quick_part = "/site/notes/{id}/{part}";
    let entrance = Router::new()
        .route("/site/code/look", post(site_sign_in::look))
        .route("/site/code/picture", post(site_sign_in::picture))
        .route("/site/code/take", post(site_sign_in::take))
        .route("/site/code/wait", post(site_sign_in::wait))
        .route("/site/sign-in", get(site_sign_in::start))
        .route(site::BACK, get(site_sign_in::back))
        .layer(within(LONGEST))
        .layer(from_fn(to_the_end))
        .layer(from_fn_with_state(astral.clone(), limit));
    Router::new()
        .route("/site/sign-out", post(site_sign_in::sign_out))
        .route("/site/me", get(site_sign_in::me))
        .route("/site/me/picture/{version}", get(site_sign_in::my_picture))
        .route("/site/me/own", post(look::own))
        .route("/site/look", get(look::look))
        .route("/site/themes/{key}", get(look::theme))
        .route("/site/wallpapers/{mark}", get(wallpapers::visit))
        .route("/site/notes", get(quick::list))
        .route("/site/notes/now", post(quick::where_are))
        .route(
            "/site/notes/{id}",
            put(quick::begin).delete(quick::take_back).layer(words),
        )
        .route("/site/news", get(pages::open))
        // An open page has already been answered by the time this could cut it.
        .layer(within(LONGEST))
        .merge(
            Router::new()
                .route(quick_part, put(quick::put))
                .layer(within(LONGEST_FILE)),
        )
        .layer(from_fn(to_the_end))
        .merge(site_friends())
        .layer(from_fn_with_state(astral.clone(), at_home))
        .merge(entrance)
        .merge(site_pictures(&astral))
        // The page itself is many small files, all at once.
        .route("/", get(site::front))
        // Its own addresses, which it reads itself.
        .route("/friends", get(site::front))
        .route("/friends/{id}", get(site::front))
        .route("/quick", get(site::front))
        .route("/me", get(site::front))
        .route("/search", get(site::front))
        .route("/site/{name}", get(site::part))
        .fallback(async || NOTHING_HERE)
        .layer(from_fn_with_state(astral.clone(), guard))
        .with_state(astral)
}

/// What a page asks about friends and messages, as `cup` does at the other address.
fn site_friends() -> Router<Arc<Astral>> {
    let uploads = Router::new()
        .route("/site/pictures/{what}", put(pictures::put::<Visitor>))
        .route(
            "/site/messages/pictures",
            put(message_files::put_picture::<Visitor>),
        )
        .layer(within(LONGEST_PICTURE));
    let files = Router::new()
        .route("/site/messages/files", put(message_files::put::<Visitor>))
        .layer(within(LONGEST_FILE));
    Router::new()
        .route("/site/friends", post(friends::change::<Visitor>))
        .route("/site/status", post(friends::status::<Visitor>))
        .route(
            "/site/profile",
            get(profile::mine::<Visitor>).post(profile::edit::<Visitor>),
        )
        .route("/site/profile/{friend}", get(profile::theirs::<Visitor>))
        .route("/site/chats/do", post(messages::from_page))
        .route("/site/chats/look", post(messages::look_from_page))
        .route("/site/space", get(space::mine::<Visitor>))
        .layer(DefaultBodyLimit::max(BIGGEST_WORDS))
        .layer(within(LONGEST))
        .merge(uploads)
        .merge(files)
        .layer(from_fn(to_the_end))
}

fn site_pictures(astral: &Arc<Astral>) -> Router<Arc<Astral>> {
    let file = "/site/messages/files/{friend}/{version}";
    Router::new()
        .route(
            "/site/pictures/{person}/{version}",
            get(pictures::get::<Visitor>),
        )
        .layer(within(LONGEST_PICTURE))
        .merge(
            Router::new()
                .route(file, get(message_files::get::<Visitor>))
                .layer(within(LONGEST_FILE)),
        )
        .layer(from_fn(site::not_kept))
        .layer(from_fn_with_state(astral.clone(), pictures_at_home))
}

fn routes(astral: Arc<Astral>) -> Router {
    let words = DefaultBodyLimit::max(BIGGEST_WORDS);
    let theirs = Router::new()
        .route(DEVICES, get(devices::list))
        .route(&format!("{DEVICES}/{{id}}"), delete(devices::sign_out))
        .route(THEMES, post(themes::change).layer(words))
        .route(&format!("{THEMES}/{{key}}"), get(themes::read))
        .route(&format!("{WALLPAPERS}/{{mark}}"), get(wallpapers::get))
        .route(QUICK, post(quick::next))
        .route(&format!("{QUICK}/{{id}}/{GOT}"), post(quick::got))
        .layer(within(LONGEST))
        .merge(
            Router::new()
                .route(
                    &format!("{PICTURES}/{{person}}/{{version}}"),
                    get(pictures::get::<Session>),
                )
                .layer(within(LONGEST_PICTURE)),
        )
        .merge(
            Router::new()
                .route(&format!("{QUICK}/{{id}}/{{part}}"), get(quick::file))
                .route(
                    &format!("{MESSAGE_FILES}/{{friend}}/{{version}}"),
                    get(message_files::get::<Session>),
                )
                .layer(within(LONGEST_FILE)),
        )
        .layer(from_fn_with_state(astral.clone(), at_home));
    let library = Router::new()
        .route(LIBRARY, get(library::list))
        .route(&format!("{LIBRARY}/{{file}}"), get(library::file))
        .route(&format!("{GET}/{OFFER}"), get(library::offer))
        .route(&format!("{GET}/{{name}}"), get(library::offered_file))
        .layer(within(LONGEST))
        .layer(from_fn_with_state(astral.clone(), at_home));
    Router::new()
        .route("/health", get(health))
        .route(OLD, get(old))
        .route(PHONE_CODE, post(devices::show).delete(devices::hide))
        .route(PHONE_DIGITS, post(devices::digits))
        .route(SIGN_IN, get(sign_in::start))
        .route("/sign-in/back", get(sign_in::back))
        .route(CLAIM, post(sign_in::claim))
        .route(CONNECT, get(connect))
        .route(FRIENDS, get(friends::list).post(friends::change::<Session>))
        .route(STATUS, post(friends::status::<Session>))
        .route(PLACES, post(look))
        .route(SPACE, get(space::mine::<Session>))
        .route(ADMIN, get(admin::everyone).post(admin::decide))
        .route(
            PROFILE,
            get(profile::mine::<Session>).post(profile::edit::<Session>),
        )
        .route(
            &format!("{PROFILE}/{{friend}}"),
            get(profile::theirs::<Session>),
        )
        // An open line has already answered by the time this could cut it.
        .layer(within(LONGEST))
        .merge(
            Router::new()
                .route(
                    &format!("{PICTURES}/{{what}}"),
                    put(pictures::put::<Session>),
                )
                .route(MESSAGE_PICTURES, put(message_files::put_picture::<Session>))
                .route(
                    &format!("{THEMES}/{{key}}/{{which}}/{{mark}}"),
                    put(wallpapers::put),
                )
                .layer(within(LONGEST_PICTURE)),
        )
        .merge(
            Router::new()
                .route(MESSAGE_FILES, put(message_files::put::<Session>))
                .layer(within(LONGEST_FILE)),
        )
        .layer(from_fn_with_state(astral.clone(), limit))
        .merge(theirs)
        .merge(library)
        .fallback(async || NOTHING_HERE)
        .layer(from_fn(to_the_end))
        .layer(DefaultBodyLimit::max(BIGGEST))
        .with_state(astral)
}

/// A phone's browser offers an answer without a kind as a file to download.
pub const NOTHING_HERE: (StatusCode, &str) = (StatusCode::NOT_FOUND, "There's nothing here.\n");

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

/// Bombers from before Astral only offers to connect once this says yes.
async fn old(State(astral): State<Arc<Astral>>) -> Result<Json<Old>, Problem> {
    let copied = astral.store.old_before().await?.whole;
    Ok(Json(Old { copied }))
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
