//! A whole Astral with a pretend Discord, on this computer, for one test.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use astral::{Astral, Discord, Sites, Store, routes};
use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Redirect;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::runtime::Runtime;

type Fields = HashMap<String, String>;

pub struct Fake {
    #[allow(dead_code, reason = "only Astral's own tests look inside")]
    pub astral: Arc<Astral>,
    #[allow(dead_code, reason = "only Astral's own tests look inside")]
    pub store: Store,
    pub address: SocketAddr,
    pub discord: Arc<FakeDiscord>,
    folder: Option<TempDir>,
    // Its own, so stopping it breaks every open line at once, like a real stop.
    runtime: Option<Runtime>,
}

/// Anju is at the browser, unless `called` says so. Her Discord id is 7.
#[derive(Default)]
pub struct FakeDiscord {
    pub says_no: AtomicBool,
    pub given_back: AtomicUsize,
    pub called: Mutex<Option<String>>,
}

impl Fake {
    pub async fn start() -> Self {
        Self::start_with(|astral| astral).await
    }

    pub async fn start_with(change: impl FnOnce(Astral) -> Astral) -> Self {
        let folder = tempfile::tempdir().unwrap();
        Self::on(folder, SocketAddr::from(([127, 0, 0, 1], 0)), change).await
    }

    async fn on(
        folder: TempDir,
        address: SocketAddr,
        change: impl FnOnce(Astral) -> Astral,
    ) -> Self {
        let runtime = Runtime::new().unwrap();
        let store = Store::open(folder.path()).unwrap();
        let discord = Arc::new(FakeDiscord::default());
        let doors = runtime.spawn(async move {
            let astral = TcpListener::bind(address).await.unwrap();
            (astral, TcpListener::bind("127.0.0.1:0").await.unwrap())
        });
        let (door, discords) = doors.await.unwrap();
        let address = door.local_addr().unwrap();
        let site = format!("http://{}", discords.local_addr().unwrap());
        let sites = Sites {
            page: format!("{site}/authorize"),
            api: site,
        };
        let back = format!("http://{address}/api/sign-in/back");
        let asking = Discord::new("astral".into(), "secret".into(), back, sites).unwrap();
        let astral = Arc::new(change(Astral::new(store.clone(), asking)));

        let pages = pages(discord.clone());
        runtime.spawn(async move { axum::serve(discords, pages).await });
        let app = routes(astral.clone()).into_make_service_with_connect_info::<SocketAddr>();
        runtime.spawn(async move { axum::serve(door, app).await });
        Self {
            astral,
            store,
            address,
            discord,
            folder: Some(folder),
            runtime: Some(runtime),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    #[allow(dead_code, reason = "only Astral's own tests look inside")]
    pub fn file(&self) -> PathBuf {
        self.folder.as_ref().unwrap().path().join("astral.db")
    }

    #[allow(dead_code, reason = "only cup's tests stop Astral")]
    pub fn stop(mut self) -> Stopped {
        Stopped {
            folder: self.folder.take().unwrap(),
            address: self.address,
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

#[allow(dead_code, reason = "only cup's tests stop Astral")]
pub struct Stopped {
    folder: TempDir,
    address: SocketAddr,
}

#[allow(dead_code, reason = "only cup's tests stop Astral")]
impl Stopped {
    pub async fn start(self) -> Fake {
        Fake::on(self.folder, self.address, |astral| astral).await
    }
}

fn pages(discord: Arc<FakeDiscord>) -> Router {
    Router::new()
        .route("/authorize", get(authorize))
        .route("/oauth2/token", post(token))
        .route("/oauth2/token/revoke", post(give_back))
        .route("/users/@me", get(me))
        .with_state(discord)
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
        && sent["redirect_uri"].ends_with("/api/sign-in/back");
    good.then(|| Json(json!({ "access_token": "token" })))
        .ok_or(StatusCode::BAD_REQUEST)
}

async fn me(State(discord): State<Arc<FakeDiscord>>, headers: HeaderMap) -> Json<Value> {
    assert_eq!(headers["authorization"], "Bearer token");
    let called = discord.called.lock().unwrap().clone();
    let name = called.unwrap_or_else(|| "Anju".to_string());
    Json(json!({ "id": "7", "username": "anju_inn", "global_name": name }))
}

async fn give_back(State(discord): State<Arc<FakeDiscord>>, Form(sent): Form<Fields>) {
    assert_eq!(sent["token"], "token");
    discord.given_back.fetch_add(1, Ordering::SeqCst);
}
