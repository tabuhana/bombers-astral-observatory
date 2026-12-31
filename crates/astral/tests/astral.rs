//! Astral as `cup` and a browser meet it.

mod fake;

use std::sync::atomic::Ordering;
use std::time::Duration;

use astral::{Limit, Pace};
use fake::Fake;
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, Response, StatusCode, redirect};
use reqwest_websocket::{Message, Upgrade, WebSocket};
use shared::{
    Back, CLAIM, CONNECT, Claim, Claimed, Device, FRIENDS, FromAstral, Kind, LIBRARY, OLD, PLACES,
    PROFILE, SIGN_IN, STATUS, Start, fingerprint,
};

const PORT: u16 = 50_000;

fn browser() -> Client {
    let stay = redirect::Policy::none();
    Client::builder().redirect(stay).build().unwrap()
}

fn next(page: &Response) -> String {
    assert_eq!(page.status(), StatusCode::SEE_OTHER);
    page.headers()["location"].to_str().unwrap().to_string()
}

/// Goes where the browser goes, up to the door of the computer that asked.
async fn approve(fake: &Fake, secret: &str) -> Option<String> {
    let start = Start {
        port: PORT,
        proof: fingerprint(secret),
    };
    let start = serde_urlencoded::to_string(start).unwrap();
    let mut address = fake.url(&format!("{SIGN_IN}?{start}"));
    for _ in ["astral", "discord", "astral again"] {
        address = next(&browser().get(address).send().await.unwrap());
    }
    let home = format!("http://127.0.0.1:{PORT}/?");
    let back: Back = serde_urlencoded::from_str(address.strip_prefix(&home).unwrap()).unwrap();
    back.code
}

async fn claim(fake: &Fake, code: &str, secret: &str) -> Response {
    claim_as(fake, code, secret, None).await
}

async fn claim_as(fake: &Fake, code: &str, secret: &str, name: Option<&str>) -> Response {
    let claim = Claim {
        code: code.to_string(),
        secret: secret.to_string(),
        device: Device::new("Inn", Kind::Pc),
        name: name.map(str::to_string),
    };
    let asked = browser().post(fake.url(CLAIM)).json(&claim);
    asked.send().await.unwrap()
}

#[tokio::test]
async fn nobody_signs_in_on_something_unknown() {
    let fake = Fake::start().await;
    let code = approve(&fake, "mine").await.unwrap();
    let device = serde_json::json!({ "name": "Hall", "kind": "fridge" });
    let claims = serde_json::json!({ "code": code, "secret": "mine", "device": device });
    let asked = browser().post(fake.url(CLAIM)).json(&claims);
    assert_eq!(
        asked.send().await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );

    // The code is still good.
    let claimed = claim(&fake, &code, "mine").await;
    assert_eq!(claimed.status(), StatusCode::OK);
}

/// Someone new, up to where they pick a name.
async fn new_here(fake: &Fake) -> String {
    let (code, suggested) = asked_for_a_name(fake).await;
    assert_eq!(suggested.unwrap(), "Anju");
    code
}

async fn asked_for_a_name(fake: &Fake) -> (String, Option<String>) {
    let code = approve(fake, "mine").await.unwrap();
    match claim(fake, &code, "mine").await.json().await.unwrap() {
        Claimed::New { code, suggested } => (code, suggested),
        other => panic!("{other:?}"),
    }
}

/// Gives the key.
async fn sign_up(fake: &Fake) -> String {
    let code = new_here(fake).await;
    let answer = claim_as(fake, &code, "mine", Some("Anju")).await;
    match answer.json().await.unwrap() {
        Claimed::SignedIn { key } => key,
        other => panic!("{other:?}"),
    }
}

async fn connect(fake: &Fake, key: &str) -> WebSocket {
    let asked = browser().get(fake.url(CONNECT)).bearer_auth(key);
    let answer = asked.upgrade().send().await.unwrap();
    let mut line = answer.into_websocket().await.unwrap();
    let Some(Ok(Message::Text(hello))) = line.next().await else {
        panic!("no hello");
    };
    let hello: FromAstral = serde_json::from_str(&hello).unwrap();
    let FromAstral::Hello { name, finder } = hello else {
        panic!("{hello:?}");
    };
    assert_eq!((name.as_str(), finder.is_some()), ("Anju", true));
    line
}

async fn anju(fake: &Fake) -> String {
    let anju = fake.store.find("7".to_string()).await.unwrap();
    anju.unwrap().id
}

async fn until(what: impl Fn() -> bool) {
    let wait = async {
        while !what() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let limit = Duration::from_secs(10);
    tokio::time::timeout(limit, wait).await.unwrap();
}

#[tokio::test]
async fn anyone_with_discord_signs_up_and_is_online() {
    let fake = Fake::start().await;
    let key = sign_up(&fake).await;
    assert_eq!(fake.discord.given_back.load(Ordering::SeqCst), 1);

    let anju = anju(&fake).await;
    assert!(!fake.astral.is_online(&anju));
    let line = connect(&fake, &key).await;
    assert!(fake.astral.is_online(&anju));
    drop(line);
    until(|| !fake.astral.is_online(&anju)).await;
}

#[tokio::test]
async fn someone_new_picks_their_own_name_and_keeps_it() {
    let fake = Fake::start().await;
    let found = async || fake.store.find("7".to_string()).await.unwrap();
    let code = new_here(&fake).await;
    let bad = claim_as(&fake, &code, "mine", Some("  ")).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    assert_eq!(found().await, None);

    let code = new_here(&fake).await;
    let thief = claim_as(&fake, &code, "theirs", Some("Sakon")).await;
    assert_eq!(thief.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(found().await, None);

    let code = new_here(&fake).await;
    let good = claim_as(&fake, &code, "mine", Some(" Innkeeper ")).await;
    assert_eq!(good.status(), StatusCode::OK);
    assert_eq!(found().await.unwrap().name, "Innkeeper");

    let code = approve(&fake, "mine").await.unwrap();
    let back = claim(&fake, &code, "mine").await.json().await.unwrap();
    assert!(matches!(back, Claimed::SignedIn { .. }));
    assert_eq!(found().await.unwrap().name, "Innkeeper");
}

#[tokio::test]
async fn a_name_that_would_be_refused_is_never_suggested() {
    let fake = Fake::start().await;
    for name in ["A", "✨✨✨", &"x".repeat(33)] {
        *fake.discord.who.lock().unwrap() = Some(("7".to_string(), name.to_string()));
        assert_eq!(asked_for_a_name(&fake).await.1, None, "{name}");
    }
}

#[tokio::test]
async fn a_code_is_only_good_once_and_only_for_who_asked() {
    let fake = Fake::start().await;
    let code = approve(&fake, "mine").await.unwrap();
    let thief = claim(&fake, &code, "theirs").await;
    assert_eq!(thief.status(), StatusCode::UNAUTHORIZED);
    let spent = claim(&fake, &code, "mine").await;
    assert_eq!(spent.status(), StatusCode::UNAUTHORIZED);

    let code = approve(&fake, "mine").await.unwrap();
    assert_eq!(claim(&fake, &code, "mine").await.status(), StatusCode::OK);
    let again = claim(&fake, &code, "mine").await;
    assert_eq!(again.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn anything_but_a_clear_yes_is_a_no() {
    let fake = Fake::start().await;
    fake.discord.says_no.store(true, Ordering::SeqCst);
    assert_eq!(approve(&fake, "mine").await, None);

    let made_up = fake.url("/sign-in/back?state=made-up&code=from-discord");
    let answer = browser().get(made_up).send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn nobody_connects_without_a_key() {
    let fake = Fake::start().await;
    let door = fake.url(CONNECT);
    let none = browser().get(&door).send().await.unwrap();
    assert_eq!(none.status(), StatusCode::UNAUTHORIZED);
    let guess = browser().get(&door).bearer_auth("guess").upgrade();
    let guess = guess.send().await.unwrap();
    assert_eq!(guess.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_line_gone_quiet_is_dropped_and_a_live_one_is_not() {
    let pace = Pace {
        ping: Duration::from_millis(50),
        gone: Duration::from_millis(500),
        ..Pace::default()
    };
    let fake = Fake::start_with(|astral| astral.with_pace(pace)).await;
    let key = sign_up(&fake).await;
    let anju = anju(&fake).await;

    let (mut say, mut hear) = connect(&fake, &key).await.split();
    let answering = tokio::spawn(async move { while hear.next().await.is_some() {} });
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(fake.astral.is_online(&anju));
    say.close().await.unwrap();
    answering.await.unwrap();
    until(|| !fake.astral.is_online(&anju)).await;

    // Never read, so never answered: what a sleeping laptop looks like.
    let _asleep = connect(&fake, &key).await;
    until(|| !fake.astral.is_online(&anju)).await;
}

#[tokio::test]
async fn a_device_signed_out_is_let_go() {
    let pace = Pace {
        ping: Duration::from_millis(20),
        using: Duration::from_millis(50),
        ..Pace::default()
    };
    let fake = Fake::start_with(|astral| astral.with_pace(pace)).await;
    let key = sign_up(&fake).await;
    let anju = anju(&fake).await;
    let (_say, mut hear) = connect(&fake, &key).await.split();
    let answering = tokio::spawn(async move { while hear.next().await.is_some() {} });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(fake.astral.is_online(&anju));

    let file = rusqlite::Connection::open(fake.file()).unwrap();
    file.execute("DELETE FROM sessions", []).unwrap();
    until(|| !fake.astral.is_online(&anju)).await;
    answering.await.unwrap();
}

#[tokio::test]
async fn a_sign_in_no_cup_would_ask_for_is_refused() {
    let fake = Fake::start().await;
    let long = "x".repeat(1000);
    let good = fingerprint("mine");
    for start in [
        String::new(),
        format!("port={PORT}&proof={long}"),
        format!("port=80&proof={good}"),
        format!("port={PORT}@example.com&proof={good}"),
    ] {
        let page = browser().get(fake.url(&format!("{SIGN_IN}?{start}")));
        let status = page.send().await.unwrap().status();
        assert_eq!(status, StatusCode::BAD_REQUEST, "{start}");
    }
}

/// Anyone can call, so every door counts, and before anyone is signed in.
#[tokio::test]
async fn a_stranger_calling_too_often_is_stopped_at_every_door() {
    for door in [
        "/health",
        OLD,
        SIGN_IN,
        "/sign-in/back",
        CLAIM,
        CONNECT,
        FRIENDS,
        STATUS,
        PROFILE,
        PLACES,
    ] {
        let fake = Fake::start_with(|astral| astral.with_limit(Limit::new(2))).await;
        let door = fake.url(door);
        let call = async || browser().get(&door).send().await.unwrap().status();
        assert_ne!(call().await, StatusCode::TOO_MANY_REQUESTS, "{door}");
        assert_ne!(call().await, StatusCode::TOO_MANY_REQUESTS, "{door}");
        assert_eq!(call().await, StatusCode::TOO_MANY_REQUESTS, "{door}");
    }

    // Whoever fetches many games at once can still sign in.
    let fake = Fake::start_with(|astral| {
        let astral = astral.with_limit(Limit::new(2));
        astral.with_limit_at_home(Limit::new(5))
    })
    .await;
    let call = async |door| browser().get(fake.url(door)).send().await.unwrap().status();
    for _ in 0..5 {
        assert_ne!(call(LIBRARY).await, StatusCode::TOO_MANY_REQUESTS);
    }
    assert_eq!(call(LIBRARY).await, StatusCode::TOO_MANY_REQUESTS);
    assert_ne!(call(SIGN_IN).await, StatusCode::TOO_MANY_REQUESTS);

    let fake = Fake::start_with(|astral| astral.with_limit(Limit::new(2))).await;
    for guess in ["one", "two"] {
        let answer = claim(&fake, guess, "mine").await;
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    }
    let answer = claim(&fake, "three", "mine").await;
    assert_eq!(answer.status(), StatusCode::TOO_MANY_REQUESTS);
}
