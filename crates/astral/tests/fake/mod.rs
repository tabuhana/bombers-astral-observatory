//! A whole Astral with a pretend Discord, on this computer, for one test.
#![allow(dead_code, reason = "each program of tests uses its own part")]

#[path = "bucket.rs"]
pub mod buckets;
pub mod towns;

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use astral::{
    Astral, Discord, Places, Seal, Site, Sites, Source, Store, keep_calls, keep_finding,
    keep_lobbies, keep_news, keep_tidy, serve,
};
use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Redirect;
use axum::routing::{get, post};
use axum::{Json, Router};
use bucket::Bucket;
use buckets::FakeBucket;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::{TcpListener, UdpSocket};
use tokio::runtime::Runtime;
use tokio::time::sleep;

/// The page of the website.
const PAGE: &[(&str, &[u8])] = &[
    ("index.html", b"<title>Bombers</title>"),
    ("page.js", b"start()"),
];

type Fields = HashMap<String, String>;
/// The one for pictures and the one for the library.
type Buckets = (Arc<FakeBucket>, Arc<FakeBucket>);

pub fn reach(place: &str) -> Bucket {
    let (id, secret) = ("bucket-id".to_string(), "bucket-secret".to_string());
    Bucket::new(place.parse().unwrap(), id, secret).unwrap()
}

/// A key for messages, another one for every letter.
pub fn seal(letter: &str) -> Arc<Seal> {
    Arc::new(Seal::new(&format!("{}=", letter.repeat(43))).unwrap())
}

pub struct Fake {
    pub astral: Arc<Astral>,
    pub store: Store,
    pub places: Places,
    /// Where the pictures are.
    pub pictures: String,
    /// Where the library is, for whoever puts something in it.
    pub shelf: String,
    pub address: SocketAddr,
    pub discord: Arc<FakeDiscord>,
    pub bucket: Arc<FakeBucket>,
    pub library: Arc<FakeBucket>,
    folder: Option<TempDir>,
    // Its own, so stopping it breaks every open line at once, like a real stop.
    runtime: Option<Runtime>,
}

/// Anju is at the browser, with Discord id 7, unless `who` is someone else.
#[derive(Default)]
pub struct FakeDiscord {
    pub says_no: AtomicBool,
    pub given_back: AtomicUsize,
    /// How often the list of towns was fetched.
    pub fetched: AtomicUsize,
    /// What to give instead of the list.
    pub towns: Mutex<Option<Vec<u8>>>,
    /// Their id and name.
    pub who: Mutex<Option<(String, String)>>,
}

impl Fake {
    pub async fn start() -> Self {
        Self::start_with(|astral| astral).await
    }

    pub async fn start_with(change: impl FnOnce(Astral) -> Astral) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let address = SocketAddr::from(([127, 0, 0, 1], 0));
        Self::on(folder, address, Buckets::default(), change).await
    }

    async fn on(
        folder: TempDir,
        address: SocketAddr,
        (bucket, library): Buckets,
        change: impl FnOnce(Astral) -> Astral,
    ) -> Self {
        let runtime = Runtime::new().unwrap();
        let store = Store::open(folder.path()).unwrap();
        let discord = Arc::new(FakeDiscord::default());
        let doors = runtime.spawn(async move {
            let astral = binds(address).await;
            let discords = TcpListener::bind("127.0.0.1:0").await.unwrap();
            (
                astral,
                discords,
                TcpListener::bind("127.0.0.1:0").await.unwrap(),
                UdpSocket::bind("127.0.0.1:0").await.unwrap(),
            )
        });
        let (door, discords, buckets, finds) = doors.await.unwrap();
        let place = format!("http://{}", buckets.local_addr().unwrap());
        let pictures = format!("{place}/pictures");
        let shelf = format!("{place}/library");
        let address = door.local_addr().unwrap();
        let finder = finds.local_addr().unwrap().port();
        let site = format!("http://{}", discords.local_addr().unwrap());
        let source = Source {
            site: format!("{site}/dump"),
            fewest: 5,
            largest: 1_000_000,
        };
        let places = Places::new(folder.path().to_path_buf(), source);
        let sites = Sites {
            page: format!("{site}/authorize"),
            api: site,
        };
        let back = format!("http://{address}/sign-in/back");
        let asking = Discord::new("astral".into(), "secret".into(), back, sites).unwrap();
        // The same door under another name, as Astral has two addresses.
        let site = format!("http://localhost:{}", address.port());
        let page = page();
        let page: Vec<_> = page
            .iter()
            .map(|(name, bytes)| (&**name, &**bytes))
            .collect();
        let site = Site::with_page(&site.parse().unwrap(), &asking, &page).unwrap();
        let astral = Astral::new(store.clone(), places.clone(), asking).with_site(Some(site));
        let astral = Arc::new(change(
            astral
                .with_bucket(Some(reach(&pictures)))
                .with_library(Some(reach(&shelf)))
                .with_address(format!("http://{address}").parse().unwrap())
                .with_messages(Some(seal("A")))
                .with_finder(Some(finder)),
        ));

        runtime.spawn(keep_tidy(astral.clone()));
        runtime.spawn(keep_lobbies(astral.clone()));
        runtime.spawn(keep_calls(astral.clone()));
        runtime.spawn(keep_news(astral.clone()));
        runtime.spawn(keep_finding(finds));
        let pages_of_bucket = buckets::pages(bucket.clone(), library.clone());
        runtime.spawn(async move { axum::serve(buckets, pages_of_bucket).await });
        let pages = pages(discord.clone());
        runtime.spawn(async move { axum::serve(discords, pages).await });
        runtime.spawn(serve(door, astral.clone()));
        Self {
            astral,
            store,
            places,
            address,
            discord,
            bucket,
            library,
            pictures,
            shelf,
            folder: Some(folder),
            runtime: Some(runtime),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    /// The same at the address of the website.
    pub fn site(&self, path: &str) -> String {
        format!("http://localhost:{}{path}", self.address.port())
    }

    pub fn file(&self) -> PathBuf {
        self.folder.as_ref().unwrap().path().join("astral.db")
    }

    pub fn stop(mut self) -> Stopped {
        Stopped {
            folder: self.folder.take().unwrap(),
            address: self.address,
            buckets: (self.bucket.clone(), self.library.clone()),
        }
    }
}

/// An Astral that starts again waits for the one before, or for another test, to let go.
async fn binds(address: SocketAddr) -> TcpListener {
    for _ in 0..200 {
        match TcpListener::bind(address).await {
            Err(error) if error.kind() == ErrorKind::AddrInUse => {
                sleep(Duration::from_millis(50)).await;
            }
            door => return door.unwrap(),
        }
    }
    panic!("{address} stays taken")
}

impl Drop for Fake {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

pub struct Stopped {
    folder: TempDir,
    address: SocketAddr,
    buckets: Buckets,
}

impl Stopped {
    pub async fn start(self) -> Fake {
        self.start_with(|astral| astral).await
    }

    pub async fn start_with(self, change: impl FnOnce(Astral) -> Astral) -> Fake {
        Fake::on(self.folder, self.address, self.buckets, change).await
    }
}

/// What's in the folder `TEST_PAGE`, for trying a real page.
fn page() -> Vec<(String, Vec<u8>)> {
    let Some(folder) = std::env::var_os("TEST_PAGE") else {
        let page = PAGE.iter();
        return page
            .map(|(name, bytes)| (name.to_string(), bytes.to_vec()))
            .collect();
    };
    let files = std::fs::read_dir(folder).unwrap().map(|file| {
        let file = file.unwrap();
        let name = file.file_name().into_string().unwrap();
        (name, std::fs::read(file.path()).unwrap())
    });
    files.collect()
}

fn pages(discord: Arc<FakeDiscord>) -> Router {
    Router::new()
        .route("/authorize", get(authorize))
        .route("/oauth2/token", post(token))
        .route("/oauth2/token/revoke", post(give_back))
        .route("/users/@me", get(me))
        .route("/dump/cities1000.zip", get(list_of_towns))
        .route("/dump/admin1CodesASCII.txt", get(towns::REGIONS))
        .route("/dump/countryInfo.txt", get(towns::COUNTRIES))
        .with_state(discord)
}

async fn list_of_towns(State(discord): State<Arc<FakeDiscord>>) -> Vec<u8> {
    discord.fetched.fetch_add(1, Ordering::SeqCst);
    let broken = discord.towns.lock().unwrap().clone();
    broken.unwrap_or_else(|| towns::zipped(&towns::TOWNS))
}

async fn authorize(
    State(discord): State<Arc<FakeDiscord>>,
    Query(asked): Query<Fields>,
) -> Redirect {
    assert_eq!(asked["client_id"], "astral");
    assert_eq!(asked["scope"], "identify");
    let answer = match discord.says_no.load(Ordering::SeqCst) {
        true => "error=access_denied",
        false => "code=from-discord",
    };
    let (back, state) = (&asked["redirect_uri"], &asked["state"]);
    Redirect::to(&format!("{back}?{answer}&state={state}"))
}

async fn token(headers: HeaderMap, Form(sent): Form<Fields>) -> Result<Json<Value>, StatusCode> {
    // "astral:secret", the way a web request carries it.
    let good = headers["authorization"] == "Basic YXN0cmFsOnNlY3JldA=="
        && sent["code"] == "from-discord"
        && sent["grant_type"] == "authorization_code"
        && sent["redirect_uri"].ends_with("/sign-in/back");
    good.then(|| Json(json!({ "access_token": "token" })))
        .ok_or(StatusCode::BAD_REQUEST)
}

async fn me(State(discord): State<Arc<FakeDiscord>>, headers: HeaderMap) -> Json<Value> {
    assert_eq!(headers["authorization"], "Bearer token");
    let who = discord.who.lock().unwrap().clone();
    let (id, name) = who.unwrap_or_else(|| ("7".to_string(), "Anju".to_string()));
    Json(json!({ "id": id, "username": "anju_inn", "global_name": name }))
}

async fn give_back(State(discord): State<Arc<FakeDiscord>>, Form(sent): Form<Fields>) {
    assert_eq!(sent["token"], "token");
    discord.given_back.fetch_add(1, Ordering::SeqCst);
}
