//! Friends and messages in a browser, with a friend at their computer.

mod fake;
mod phone;

use std::time::Duration;

use astral::{Limit, Pace};
use fake::Fake;
use fake::buckets::DOT;
use futures_util::future::join_all;
use phone::{Browser, Computer, Listening};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use shared::{Device, FRIENDS, FromAstral, Kind};
use tokio::time::sleep;

const WITH_FRIENDS: &str = "news?friends=yes";

async fn browser<'a>(fake: &'a Fake, of: &Computer<'_>) -> Browser<'a> {
    let device = Device::new("iPhone", Kind::Phone);
    let key = fake.astral.let_in(of.id.clone(), device, true).await;
    Browser::with_key(fake, &key.unwrap())
}

/// Two friends, one of them in a browser.
async fn friends<'a>(fake: &'a Fake) -> (Browser<'a>, Computer<'a>, Computer<'a>) {
    let anju = Computer::new(fake, "Anju").await;
    let kafei = Computer::new(fake, "Kafei").await;
    let phone = browser(fake, &anju).await;
    let theirs: Value = kafei
        .asks(Method::GET, FRIENDS, None)
        .await
        .json()
        .await
        .unwrap();
    let added = phone.asks("friends", json!({ "do": "add", "code": theirs["code"] }));
    assert_eq!(added.await["went"], "asked");
    let accept = json!({ "do": "accept", "id": anju.id });
    kafei.asks(Method::POST, FRIENDS, Some(accept)).await;
    (phone, anju, kafei)
}

async fn next(news: &mut Listening, says: &str) -> Value {
    loop {
        let next = news.next().await;
        let word = next["says"].as_str().unwrap();
        let known = [
            "hello", "friends", "chats", "chat", "message", "writing", "profile",
        ];
        assert!(known.contains(&word), "a page doesn't know {word}");
        if word == says {
            return next;
        }
    }
}

async fn write(from: &Browser<'_>, to: &str, mark: &str, words: &str) -> Value {
    let what = json!({ "do": "write", "friend": to, "mark": mark, "words": words });
    from.asks("chats/do", what).await
}

fn is_online(friends: &Value, who: &str) -> bool {
    let online = friends["online"].as_array().unwrap();
    online.iter().any(|friend| friend["id"] == who)
}

#[tokio::test]
async fn messages_go_both_ways_and_come_by_themselves() {
    let fake = Fake::start().await;
    let (phone, anju, mut kafei) = friends(&fake).await;
    let mut news = phone.listens_to(WITH_FRIENDS).await;
    assert_eq!(news.next().await, json!({ "says": "hello" }));
    let chats = next(&mut news, "chats").await;
    assert_eq!(chats["you"], anju.id);
    assert_eq!(chats["chats"], json!([]));

    let went = write(&phone, &kafei.id, "m1", "see you at dawn").await;
    assert_eq!(went, json!({ "went": "done" }));
    let mine = next(&mut news, "message").await;
    assert_eq!(
        (&mine["friend"], &mine["message"]["mark"]),
        (&json!(kafei.id), &json!("m1"))
    );
    // The same one again is no second one, and its writer hears where it is.
    write(&phone, &kafei.id, "m1", "see you at dawn").await;
    assert_eq!(
        next(&mut news, "message").await["message"]["at"],
        mine["message"]["at"]
    );
    let heard = kafei.line.hears(|said| match said {
        FromAstral::Message { message, .. } => message.words,
        _ => None,
    });
    assert_eq!(heard.await, "see you at dawn");

    // And back, from another browser.
    let other = browser(&fake, &kafei).await;
    write(&other, &anju.id, "m2", "I will be there").await;
    let theirs = next(&mut news, "message").await;
    assert_eq!(theirs["message"]["words"], "I will be there");
    assert_eq!(next(&mut news, "chat").await["chat"]["new"], 1);
    let at = &theirs["message"]["at"];
    let read = json!({ "do": "read", "friend": kafei.id, "at": at });
    phone.asks("chats/do", read).await;
    assert_eq!(next(&mut news, "chat").await["chat"]["new"], 0);
    let writing = json!({ "do": "writing", "friend": anju.id });
    other.asks("chats/do", writing).await;
    assert_eq!(next(&mut news, "writing").await["friend"], kafei.id);

    let page = json!({ "look": "page", "friend": kafei.id });
    let page = phone.asks("chats/look", page).await;
    let words = page["messages"].as_array().unwrap();
    let words: Vec<_> = words.iter().map(|one| &one["words"]).collect();
    assert_eq!(words, ["see you at dawn", "I will be there"]);
    let found = phone.asks("chats/look", json!({ "look": "search", "words": "dawn" }));
    assert_eq!(found.await["matches"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn nobody_else_gets_at_anything_and_a_removed_friend_neither() {
    let fake = Fake::start().await;
    let (phone, anju, kafei) = friends(&fake).await;
    let cremia = Computer::new(&fake, "Cremia").await;
    let stranger = browser(&fake, &cremia).await;
    write(&phone, &kafei.id, "m1", "only for you").await;

    let page = json!({ "look": "page", "friend": kafei.id });
    assert_eq!(stranger.asks("chats/look", page).await["went"], "no");
    assert_eq!(write(&stranger, &kafei.id, "m2", "hey").await["went"], "no");
    let search = json!({ "look": "search", "words": "only" });
    let found = stranger.asks("chats/look", search).await;
    assert_eq!(found["matches"], json!([]));
    let profile = format!("profile/{}", kafei.id);
    assert_eq!(
        stranger.gets(&profile).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(phone.gets(&profile).await.status(), StatusCode::OK);

    // Without a cookie, from another site, and with a computer's key: none of them.
    let nobody = Browser::new(&fake);
    for path in ["news?friends=yes", "profile", "space", "pictures/a/b.png"] {
        assert_eq!(
            nobody.gets(path).await.status(),
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    for path in ["friends", "status", "profile", "chats/do", "chats/look"] {
        let asked = Client::new().post(fake.site(&format!("/site/{path}")));
        let asked = asked.header("cookie", phone.cookies()).json(&json!({}));
        let answer = asked.send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{path}");
    }
    let as_computer = Client::new().get(fake.site("/site/profile"));
    let answer = as_computer.bearer_auth(&anju.key).send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);

    let block = json!({ "do": "block", "id": anju.id });
    kafei.asks(Method::POST, FRIENDS, Some(block)).await;
    assert_eq!(write(&phone, &kafei.id, "m3", "why?").await["went"], "no");
    assert_eq!(phone.gets(&profile).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn pictures_and_files_are_only_for_the_two_and_kept_by_no_browser() {
    let fake = Fake::start().await;
    let (phone, _, kafei) = friends(&fake).await;
    let other = browser(&fake, &kafei).await;
    let mut news = other.listens_to(WITH_FRIENDS).await;
    let sends = async |to: &str, bytes: &[u8], name: &str| {
        let up = phone.sends(&format!("messages/{to}"), bytes.to_vec()).await;
        let up: Value = up.json().await.unwrap();
        let with = json!({ "version": up["version"], "name": name });
        let what = json!({
            "do": "write", "friend": kafei.id, "mark": name, "words": "", "with": with
        });
        assert_eq!(phone.asks("chats/do", what).await["went"], "done");
    };
    sends("pictures", DOT, "dot.png").await;
    let by = next(&mut news, "message").await["message"].clone();
    let picture = by["picture"]["version"].as_str().unwrap().to_string();
    sends(
        "files",
        b"<script>alert()</script>",
        "Karte für Dich\r\n.html",
    )
    .await;
    let file = next(&mut news, "message").await["message"]["file"]["version"].clone();
    let writer = by["by"].as_str().unwrap();

    let there = |version: &str| format!("messages/files/{writer}/{version}");
    let picture = other.gets(&there(&picture)).await;
    assert_eq!(picture.headers()["content-type"], "image/png");
    assert_eq!(picture.headers()["cache-control"], "no-store");
    let file = there(file.as_str().unwrap());
    let saved = other.gets(&file).await;
    let headers = saved.headers().clone();
    assert_eq!(headers["content-type"], "application/octet-stream");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["cache-control"], "no-store");
    let name = headers["content-disposition"].to_str().unwrap();
    assert!(
        name.starts_with("attachment; filename*=UTF-8''Karte%20f%C3%BCr%20Dich"),
        "{name}"
    );
    assert_eq!(
        saved.bytes().await.unwrap(),
        &b"<script>alert()</script>"[..]
    );

    let cremia = Computer::new(&fake, "Cremia").await;
    let stranger = browser(&fake, &cremia).await;
    assert_eq!(stranger.gets(&file).await.status(), StatusCode::NOT_FOUND);
    assert!(phone.sees("space").await["used"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn their_page_makes_someone_online_and_a_little_longer() {
    let fake = Fake::start_with(|astral| {
        astral.with_pace(Pace {
            page_stays: Duration::from_millis(600),
            ..Pace::default()
        })
    })
    .await;
    let (phone, anju, kafei) = friends(&fake).await;
    let me = anju.id.clone();
    drop(anju);
    let other = browser(&fake, &kafei).await;
    let mut news = other.listens_to(WITH_FRIENDS).await;
    while is_online(&next(&mut news, "friends").await, &me) {}

    // Today's page shows no friends, and isn't being here.
    let old = phone.listens().await;
    let mut page = phone.listens_to(WITH_FRIENDS).await;
    next(&mut page, "hello").await;
    assert!(is_online(&next(&mut news, "friends").await, &me));
    drop(page);
    sleep(Duration::from_millis(200)).await;
    assert!(fake.astral.is_online(&me));
    assert!(!is_online(&next(&mut news, "friends").await, &me));
    drop(old);

    // Hidden is hidden at once, and signed out is gone at once.
    let mut page = phone.listens_to(WITH_FRIENDS).await;
    next(&mut page, "hello").await;
    assert!(is_online(&next(&mut news, "friends").await, &me));
    phone
        .says(Method::POST, "status", Some(json!("offline")))
        .await;
    assert!(!is_online(&next(&mut news, "friends").await, &me));
    phone.says(Method::POST, "sign-out", None).await;
    while page.next().await != json!({ "says": "signed-out" }) {}
    assert!(page.is_over().await);
    sleep(Duration::from_millis(100)).await;
    assert!(!fake.astral.is_online(&me));
}

#[tokio::test]
async fn a_page_without_friends_hears_nothing_of_them() {
    let fake = Fake::start().await;
    let (phone, anju, kafei) = friends(&fake).await;
    let mut news = phone.listens().await;
    assert_eq!(news.next().await, json!({ "says": "hello" }));
    let other = browser(&fake, &kafei).await;
    write(&other, &anju.id, "m1", "hello?").await;
    phone.says(Method::POST, "sign-out", None).await;
    loop {
        let next = news.next().await;
        assert_ne!(next["says"], "message");
        if next["says"] == "signed-out" {
            return;
        }
    }
}

#[tokio::test]
async fn whoever_writes_too_fast_waits_and_then_hears_so() {
    let fake = Fake::start_with(|astral| {
        let pace = Pace {
            change: Duration::from_secs(4),
            ..Pace::default()
        };
        astral
            .with_limit_at_home(Limit::new(u32::MAX))
            .with_pace(pace)
    })
    .await;
    let (phone, _, kafei) = friends(&fake).await;
    let six = (0..6).map(async |mark: u8| {
        let what = json!({
            "do": "write", "friend": kafei.id, "mark": mark.to_string(), "words": "hey"
        });
        let answer = phone.says(Method::POST, "chats/do", Some(what)).await;
        answer.status()
    });
    let six = join_all(six).await;
    let went = six.iter().filter(|status| **status == StatusCode::OK);
    assert_eq!(went.count(), 3);
    let too_fast = StatusCode::TOO_MANY_REQUESTS;
    let refused = six.iter().filter(|status| **status == too_fast);
    assert_eq!(refused.count(), 3);
}

#[tokio::test]
async fn the_pages_own_addresses_give_the_page() {
    let fake = Fake::start().await;
    for path in [
        "/",
        "/friends",
        "/friends/01ABC",
        "/quick",
        "/me",
        "/search",
    ] {
        let page = reqwest::get(fake.site(path)).await.unwrap();
        assert_eq!(page.status(), StatusCode::OK, "{path}");
        assert!(page.text().await.unwrap().contains("Bombers"), "{path}");
    }
    let page = reqwest::get(fake.url("/friends/01ABC")).await.unwrap();
    assert_eq!(page.status(), StatusCode::NOT_FOUND);
}
