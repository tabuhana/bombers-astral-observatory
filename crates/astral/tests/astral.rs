//! Astral as `cup` and a browser meet it.

mod fake;

use std::sync::atomic::Ordering;
use std::time::Duration;

use astral::{Limit, Pace};
use fake::Fake;
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, Response, StatusCode, redirect};
use reqwest_websocket::{Message, Upgrade, WebSocket};
use shared::{Back, CLAIM, CONNECT, Claim, FromAstral, SIGN_IN, SignedIn, Start, fingerprint};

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
    let claim = Claim {
        code: code.to_string(),
        secret: secret.to_string(),
    };
    let asked = browser().post(fake.url(CLAIM)).json(&claim);
    asked.send().await.unwrap()
}

async fn signed_in(fake: &Fake) -> SignedIn {
    let code = approve(fake, "mine").await.unwrap();
    claim(fake, &code, "mine").await.json().await.unwrap()
}

async fn connect(fake: &Fake, key: &str) -> WebSocket {
    let asked = browser().get(fake.url(CONNECT)).bearer_auth(key);
    let answer = asked.upgrade().send().await.unwrap();
    let mut line = answer.into_websocket().await.unwrap();
    let Some(Ok(Message::Text(hello))) = line.next().await else {
        panic!("no hello");
    };
    let hello: FromAstral = serde_json::from_str(&hello).unwrap();
    let name = "Anju".to_string();
    assert_eq!(hello, FromAstral::Hello { name });
    line
}

async fn anju(fake: &Fake) -> String {
    let anju = fake.store.welcome("7".to_string(), String::new());
    anju.await.unwrap().id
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
    let signed_in = signed_in(&fake).await;
    assert_eq!(signed_in.name, "Anju");
    assert_eq!(fake.discord.given_back.load(Ordering::SeqCst), 1);

    let anju = anju(&fake).await;
    assert!(!fake.astral.is_online(&anju));
    let line = connect(&fake, &signed_in.key).await;
    assert!(fake.astral.is_online(&anju));
    drop(line);
    until(|| !fake.astral.is_online(&anju)).await;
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
    };
    let fake = Fake::start_with(|astral| astral.with_pace(pace)).await;
    let key = signed_in(&fake).await.key;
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
    for door in ["/health", SIGN_IN, "/sign-in/back", CLAIM, CONNECT] {
        let fake = Fake::start_with(|astral| astral.with_limit(Limit::new(2))).await;
        let door = fake.url(door);
        let call = async || browser().get(&door).send().await.unwrap().status();
        assert_ne!(call().await, StatusCode::TOO_MANY_REQUESTS, "{door}");
        assert_ne!(call().await, StatusCode::TOO_MANY_REQUESTS, "{door}");
        assert_eq!(call().await, StatusCode::TOO_MANY_REQUESTS, "{door}");
    }

    let fake = Fake::start_with(|astral| astral.with_limit(Limit::new(2))).await;
    for guess in ["one", "two"] {
        let answer = claim(&fake, guess, "mine").await;
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    }
    let answer = claim(&fake, "three", "mine").await;
    assert_eq!(answer.status(), StatusCode::TOO_MANY_REQUESTS);
}
