//! The website as a browser meets it, and a computer that lets a phone in.

mod fake;
mod phone;

use std::sync::atomic::Ordering;
use std::time::Duration;

use astral::{Astral, Limit, Pace};
use fake::Fake;
use phone::{Browser, Computer, a_note};
use reqwest::{Client, Method, StatusCode};
use rusqlite::Connection;
use serde_json::{Value, json};
use shared::{CONNECT, FRIENDS, Kind, LetIn, PHONE_CODE, PROFILE, QUICK, SPACE};

#[tokio::test]
async fn a_phone_is_let_in_by_the_digits_it_shows() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::new(&fake);
    let code = inn.code().await;

    let look = phone.asks("code/look", json!({ "code": code })).await;
    assert_eq!(
        look,
        json!({ "says": "theirs", "name": "Anju", "picture": false })
    );
    let take = json!({ "code": code, "device": { "name": "iPhone", "kind": "phone" } });
    let taken = phone.asks("code/take", take.clone()).await;
    assert_eq!(taken["says"], "digits");
    let other = Browser::new(&fake);
    assert_eq!(
        other.asks("code/take", take).await,
        json!({ "says": "over" })
    );
    let look = other.asks("code/look", json!({ "code": code })).await;
    assert_eq!(look, json!({ "says": "over" }));

    let (asking, device) = inn.asked().await;
    assert_eq!((device.name.as_str(), device.kind), ("iPhone", Kind::Phone));
    let digits = taken["digits"].as_str().unwrap();
    let (waited, let_in) = tokio::join!(
        phone.asks("code/wait", json!(null)),
        inn.says(&asking, Some(digits))
    );
    assert_eq!(let_in, LetIn::SignedIn);
    assert_eq!(waited, json!({ "says": "signed-in" }));

    let me = phone.sees("me").await;
    assert_eq!((&me["name"], &me["stays"]), (&json!("Anju"), &json!(true)));
    assert_eq!(me["device"]["name"], "iPhone");
    let devices = inn.devices().await;
    let names: Vec<_> = devices.iter().map(|one| one.device.name.as_str()).collect();
    assert_eq!(names, ["Inn", "iPhone"]);
    assert!(devices[0].here && !devices[1].here);
    assert_eq!(devices[1].id, me["device"]["id"]);
}

#[tokio::test]
async fn wrong_digits_let_nobody_in() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    for digits in [Some("?"), None] {
        let phone = Browser::new(&fake);
        phone.takes(&inn.code().await).await;
        let (asking, _) = inn.asked().await;
        assert_eq!(inn.says(&asking, digits).await, LetIn::No);
        let waited = phone.asks("code/wait", json!(null)).await;
        assert_eq!(waited, json!({ "says": "no" }));
        assert_eq!(phone.gets("me").await.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(inn.devices().await.len(), 1);
}

#[tokio::test]
async fn somebody_else_cannot_answer_or_take_part() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let shop = Computer::new(&fake, "Kafei").await;
    let phone = Browser::new(&fake);
    let digits = phone.takes(&inn.code().await).await;
    let (asking, _) = inn.asked().await;

    assert_eq!(shop.says(&asking, Some(&digits)).await, LetIn::Over);
    let stranger = Browser::new(&fake);
    let waited = stranger.asks("code/wait", json!(null)).await;
    assert_eq!(waited, json!({ "says": "over" }));
    let theirs = inn.devices().await[0].id.clone();
    assert!(!shop.signs_out(&theirs).await);
    assert_eq!(inn.devices().await.len(), 1);
}

#[tokio::test]
async fn a_code_ends_when_it_is_hidden() {
    let fake = Fake::start().await;
    let inn = Computer::new(&fake, "Anju").await;
    let code = inn.code().await;
    inn.asks(Method::DELETE, PHONE_CODE, None).await;
    let phone = Browser::new(&fake);
    let look = phone.asks("code/look", json!({ "code": code })).await;
    assert_eq!(look, json!({ "says": "over" }));
}

#[tokio::test]
async fn signing_a_phone_out_ends_it_at_once() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    let mut news = phone.listens().await;
    assert_eq!(news.next().await, json!({ "says": "hello" }));

    let id = inn.devices().await[1].id.clone();
    assert!(inn.signs_out(&id).await);
    assert!(!inn.signs_out(&id).await);
    assert_eq!(news.next().await, json!({ "says": "signed-out" }));
    assert!(news.is_over().await);
    assert_eq!(phone.gets("me").await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn signing_a_computer_out_ends_its_line() {
    let fake = Fake::start().await;
    let inn = Computer::new(&fake, "Anju").await;
    let kitchen = inn.another("Kitchen").await;
    let mut line = kitchen.line;
    let id = inn.devices().await[1].id.clone();
    assert!(inn.signs_out(&id).await);
    while line.next_text().await.is_some() {}
    assert_eq!(inn.devices().await.len(), 1);
}

#[tokio::test]
async fn each_key_opens_only_its_own_half() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;

    let with_cups = Client::new()
        .get(fake.url(FRIENDS))
        .bearer_auth(phone.key());
    let answer = with_cups.send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    let stolen = Browser::with_key(&fake, &inn.key);
    assert_eq!(stolen.gets("me").await.status(), StatusCode::UNAUTHORIZED);

    // Neither half is at the address of the other.
    for path in [PROFILE, SPACE, CONNECT] {
        let there = Client::new().get(fake.site(path)).bearer_auth(&inn.key);
        let there = there.send().await.unwrap();
        assert_eq!(there.status(), StatusCode::NOT_FOUND, "{path}");
    }
    // This one is a page there, the same for everybody.
    let there = Client::new().get(fake.site(FRIENDS)).bearer_auth(&inn.key);
    let there = there.send().await.unwrap().text().await.unwrap();
    assert_eq!(there, "<title>Bombers</title>");
    for path in ["/", "/site/me", "/site/page.js"] {
        let there = Client::new().get(fake.url(path)).send().await.unwrap();
        assert_eq!(there.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn an_address_that_isnt_there_is_no_file_to_download() {
    let fake = Fake::start().await;
    for address in [
        fake.url("/try/"),
        fake.url("/"),
        fake.site("/try/"),
        fake.site("/site/try"),
    ] {
        let there = Client::new().get(&address).send().await.unwrap();
        assert_eq!(there.status(), StatusCode::NOT_FOUND, "{address}");
        let kind = there.headers()["content-type"].to_str().unwrap();
        assert!(kind.starts_with("text/plain"), "{address}: {kind}");
        assert_eq!(there.text().await.unwrap(), "There's nothing here.\n");
    }
}

#[tokio::test]
async fn only_the_page_itself_changes_anything() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    for origin in [None, Some("https://astral.example.com"), Some("null")] {
        let mut out = Client::new()
            .post(fake.site("/site/sign-out"))
            .header("cookie", phone.cookies());
        if let Some(origin) = origin {
            out = out.header("origin", origin);
        }
        assert_eq!(out.send().await.unwrap().status(), StatusCode::FORBIDDEN);
    }
    let looks = Client::new().head(fake.site("/")).send().await.unwrap();
    assert_eq!(looks.status(), StatusCode::OK);
    assert_eq!(phone.gets("me").await.status(), StatusCode::OK);
    let out = phone.says(Method::POST, "sign-out", None).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    assert_eq!(phone.gets("me").await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(inn.devices().await.len(), 1);
}

#[tokio::test]
async fn the_page_comes_with_its_rules_and_only_once() {
    let fake = Fake::start().await;
    let front = Client::new().get(fake.site("/")).send().await.unwrap();
    assert_eq!(front.status(), StatusCode::OK);
    let headers = front.headers().clone();
    assert_eq!(headers["content-type"], "text/html; charset=utf-8");
    let policy = headers["content-security-policy"].to_str().unwrap();
    assert!(policy.starts_with("default-src 'none'"), "{policy}");
    assert!(!policy.contains("unsafe"), "{policy}");
    assert_eq!(front.text().await.unwrap(), "<title>Bombers</title>");

    let again = Client::new().get(fake.site("/"));
    let again = again.header("if-none-match", &headers["etag"]);
    let again = again.send().await.unwrap();
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    let script = Client::new().get(fake.site("/site/page.js"));
    let script = script.send().await.unwrap();
    assert_eq!(script.headers()["service-worker-allowed"], "/");
    let none = Client::new().get(fake.site("/site/other.js"));
    assert_eq!(none.send().await.unwrap().status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn with_discord_it_stays_only_when_that_is_ticked() {
    let fake = Fake::start().await;
    // Discord says that it's id 7.
    fake.store.join("7".into(), "Anju".into()).await.unwrap();
    for (stay, stays) in [("yes", true), ("no", false)] {
        let browser = Browser::new(&fake);
        assert_eq!(browser.goes_to_discord(stay).await, "/");
        let me = browser.sees("me").await;
        assert_eq!(me["stays"], stays);
        assert_eq!(me["device"]["name"], "Browser on Windows");
        assert_eq!(me["device"]["kind"], "browser");
        assert_eq!(browser.last_cookie().contains("Max-Age"), stays);
    }
}

#[tokio::test]
async fn one_that_does_not_stay_ends_by_itself() {
    let fake = Fake::start().await;
    fake.store.join("7".into(), "Anju".into()).await.unwrap();
    let browser = Browser::new(&fake);
    browser.goes_to_discord("no").await;
    let file = Connection::open(fake.file()).unwrap();
    let late = "UPDATE sessions SET until = unixepoch()";
    file.execute(late, []).unwrap();
    assert_eq!(browser.gets("me").await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_way_back_from_discord_only_counts_where_it_began() {
    let fake = Fake::start().await;
    fake.store.join("7".into(), "Anju".into()).await.unwrap();
    let (began, other) = (Browser::new(&fake), Browser::new(&fake));
    let back = began.up_to_the_way_back("yes").await;
    assert_eq!(other.follows(&back).await, "/?sign-in=elsewhere");
    assert_eq!(other.gets("me").await.status(), StatusCode::UNAUTHORIZED);
    // It worked once, wherever that was.
    assert_eq!(began.follows(&back).await, "/?sign-in=late");
}

#[tokio::test]
async fn discord_can_say_no_or_know_nobody() {
    let fake = Fake::start().await;
    let browser = Browser::new(&fake);
    assert_eq!(browser.goes_to_discord("yes").await, "/?sign-in=nobody");
    fake.discord.says_no.store(true, Ordering::SeqCst);
    assert_eq!(browser.goes_to_discord("yes").await, "/?sign-in=no");
    assert_eq!(browser.gets("me").await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_computer_that_comes_back_is_asked_again() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::new(&fake);
    phone.takes(&inn.code().await).await;
    let (asking, _) = inn.asked().await;
    inn.comes_back().await;
    assert_eq!(inn.asked().await.0, asking);
}

#[tokio::test]
async fn a_note_waits_until_one_computer_has_it() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    assert_eq!(inn.notes_waiting().await, 0);
    let phone = Browser::of(&fake, &mut inn).await;
    let mut news = phone.listens().await;
    news.next().await;

    let sent = phone
        .sends_note("note-one-1", "Shirt", &[("photo-1", b"photo")])
        .await;
    assert_eq!(sent, json!({ "says": "waiting" }));
    assert_eq!(inn.notes_waiting().await, 1);
    let waiting = json!({ "says": "note", "id": "note-one-1", "now": "waiting" });
    assert_eq!(news.next().await, waiting);
    let list = phone.sees("notes").await;
    assert_eq!(list["notes"][0]["words"], "Shirt");
    assert_eq!(list["notes"][0]["files"], json!(["photo-1"]));

    let note = inn.next_note().await.unwrap();
    assert_eq!(
        (note.from.as_str(), note.words.as_str()),
        ("iPhone", "Shirt")
    );
    assert_eq!(phone.where_is("note-one-1").await, "fetching");
    let kitchen = inn.another("Kitchen").await;
    assert!(kitchen.next_note().await.is_none());
    assert!(!kitchen.got(&note.id).await);
    // Stopped halfway, it gets the same one.
    assert_eq!(inn.next_note().await.unwrap(), note);
    let file = format!("{QUICK}/note-one-1/photo-1");
    let bytes = inn.asks(Method::GET, &file, None).await.bytes().await;
    assert_eq!(&bytes.unwrap()[..], b"photo");
    assert!(inn.got(&note.id).await && inn.got(&note.id).await);

    assert_eq!(phone.where_is("note-one-1").await, "fetched");
    assert_eq!(phone.sees("notes").await["notes"], json!([]));
    // Sent once more, it isn't there twice.
    let again = phone.sends_note("note-one-1", "Shirt", &[("photo-1", b"photo")]);
    assert_eq!(again.await, json!({ "says": "fetched" }));
    assert!(inn.next_note().await.is_none());
    fake.until_bucket_has(0).await;
}

#[tokio::test]
async fn nothing_of_a_note_can_be_read_where_it_lies() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    let photo = b"a photo of a shirt";
    phone
        .sends_note("note-one-1", "A secret shirt", &[("photo-1", photo)])
        .await;

    let lies = fake.bucket.files.lock().unwrap().clone();
    assert_eq!(lies.len(), 1);
    let holds = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|part| part == what);
    assert!(lies.keys().all(|name| name.contains("quick/")));
    assert!(!lies.values().any(|bytes| holds(bytes, b"photo")));
    for ends in ["db", "db-wal"] {
        let file = std::fs::read(fake.file().with_extension(ends)).unwrap();
        assert!(!holds(&file, b"secret shirt"), "{ends}");
    }
}

#[tokio::test]
async fn a_note_that_came_halfway_goes_on_where_it_stopped() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    let files: [(&str, &[u8]); 2] = [("photo-1", b"one"), ("recording", b"two")];
    let says = phone.begins_note("note-one-1", "", &files).await;
    assert_eq!(
        says,
        json!({ "says": "go-on", "missing": ["photo-1", "recording"] })
    );
    let says = phone.puts("note-one-1", "photo-1", b"one").await;
    assert_eq!(says, json!({ "says": "go-on", "missing": ["recording"] }));
    assert_eq!(phone.where_is("note-one-1").await, "arriving");
    assert!(inn.next_note().await.is_none());

    // Too short, too long, and one that was never said.
    for (part, bytes, no) in [
        ("recording", &b"tw"[..], StatusCode::BAD_REQUEST),
        (
            "recording",
            &b"two and more"[..],
            StatusCode::PAYLOAD_TOO_LARGE,
        ),
        ("photo-2", &b"two"[..], StatusCode::NOT_FOUND),
    ] {
        let path = format!("notes/note-one-1/{part}");
        let answer = phone.sends(&path, bytes.to_vec()).await;
        assert_eq!(answer.status(), no);
    }
    let says = phone.begins_note("note-one-1", "", &files).await;
    assert_eq!(says, json!({ "says": "go-on", "missing": ["recording"] }));
    let says = phone.puts("note-one-1", "recording", b"two").await;
    assert_eq!(says, json!({ "says": "waiting" }));
}

#[tokio::test]
async fn one_that_stays_halfway_is_forgotten_after_a_day() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    let files: [(&str, &[u8]); 2] = [("photo-1", b"one"), ("photo-2", b"two")];
    phone.begins_note("note-one-1", "", &files).await;
    phone.puts("note-one-1", "photo-1", b"one").await;
    phone.sends_note("note-two-2", "whole", &[]).await;
    let file = Connection::open(fake.file()).unwrap();
    let yesterday = "UPDATE quick_notes SET came = came - 25 * 3600 * 1000";
    file.execute(yesterday, []).unwrap();
    fake.store.forget_notes().await.unwrap();

    assert_eq!(phone.where_is("note-one-1").await, "unknown");
    assert_eq!(phone.where_is("note-two-2").await, "waiting");
    phone.sends_note("note-three", "x", &[]).await;
    phone.takes_back("note-three").await;
    fake.until_bucket_has(0).await;
}

#[tokio::test]
async fn a_note_can_be_taken_back_until_a_computer_begins() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    phone
        .sends_note("note-one-1", "Shirt", &[("photo-1", b"photo")])
        .await;
    assert_eq!(
        phone.takes_back("note-one-1").await,
        json!({ "says": "gone" })
    );
    assert_eq!(
        phone.takes_back("note-one-1").await,
        json!({ "says": "gone" })
    );
    fake.until_bucket_has(0).await;
    assert!(inn.next_note().await.is_none());

    phone.sends_note("note-two-2", "Shoes", &[]).await;
    inn.next_note().await.unwrap();
    assert_eq!(
        phone.takes_back("note-two-2").await,
        json!({ "says": "too-late" })
    );
}

#[tokio::test]
async fn one_taken_back_is_known_and_never_comes_again() {
    let hold = Duration::from_millis(100);
    let pace = Pace {
        hold,
        ..Pace::default()
    };
    let fake = Fake::start_with(|astral| astral.with_pace(pace)).await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    let photo: [(&str, &[u8]); 1] = [("photo-1", b"photo")];
    let back = json!({ "says": "taken-back" });

    phone.begins_note("note-halfway", "Shirt", &photo).await;
    phone.takes_back("note-halfway").await;
    // Said again by a page that never heard the answer.
    assert_eq!(
        phone.begins_note("note-halfway", "Shirt", &photo).await,
        back
    );
    // This one overtook the note itself.
    phone.takes_back("note-later").await;
    assert_eq!(phone.begins_note("note-later", "Shoes", &[]).await, back);
    // Fetched too slowly, then taken back.
    phone.sends_note("note-slow", "Socks", &[]).await;
    inn.next_note().await.unwrap();
    tokio::time::sleep(2 * hold).await;
    phone.takes_back("note-slow").await;
    assert!(!inn.got("note-slow").await);

    let file = Connection::open(fake.file()).unwrap();
    let yesterday = "UPDATE quick_notes SET came = came - 25 * 3600 * 1000";
    file.execute(yesterday, []).unwrap();
    fake.store.forget_notes().await.unwrap();
    for id in ["note-halfway", "note-later", "note-slow"] {
        assert_eq!(phone.where_is(id).await, "taken-back");
    }
    assert!(inn.next_note().await.is_none());
}

/// A phone and the computers of one home share an address.
#[tokio::test]
async fn a_busy_phone_doesnt_keep_its_home_out() {
    let few = |astral: Astral| {
        let astral = astral.with_limit(Limit::new(20));
        astral.with_limit_at_home(Limit::new(60))
    };
    let fake = Fake::start_with(few).await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    for _ in 0..40 {
        let look = phone.says(Method::GET, "look", None).await;
        assert_eq!(look.status(), StatusCode::OK);
    }
    inn.code().await;

    for _ in 0..20 {
        phone.says(Method::GET, "look", None).await;
    }
    let look = phone.says(Method::GET, "look", None).await;
    assert_eq!(look.status(), StatusCode::TOO_MANY_REQUESTS);
    inn.code().await;
}

#[tokio::test]
async fn one_nobody_finishes_is_free_for_the_next_computer() {
    let pace = Pace {
        hold: Duration::from_millis(400),
        ..Pace::default()
    };
    let fake = Fake::start_with(|astral| astral.with_pace(pace)).await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    let mut kitchen = inn.another("Kitchen").await;
    phone.sends_note("note-one-1", "Shirt", &[]).await;
    assert_eq!(kitchen.until_waiting(1).await, 1);
    inn.next_note().await.unwrap();
    assert_eq!(kitchen.until_waiting(0).await, 0);
    assert_eq!(kitchen.until_waiting(1).await, 1);
    let note = kitchen.next_note().await.unwrap();
    assert!(!inn.got(&note.id).await);
    assert!(kitchen.got(&note.id).await);
}

#[tokio::test]
async fn odd_notes_and_full_ones_are_not_taken() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    let long = "x".repeat(10_001);
    let svg = json!({ "made": 1, "words": "x",
        "files": [{ "part": "photo-1", "type": "image/svg+xml", "size": 1 }] });
    for (id, note) in [
        ("note-one-1", a_note("  ", &[])),
        ("note-one-1", a_note(&long, &[])),
        ("Note..1234", a_note("x", &[])),
        ("note-one-1", a_note("x", &[("photo-1", 1), ("photo-1", 1)])),
        ("note-one-1", svg),
    ] {
        let says = phone
            .says(Method::PUT, &format!("notes/{id}"), Some(note))
            .await;
        let says: Value = says.json().await.unwrap();
        assert_eq!(says["says"], "wrong", "{says}");
    }
    let file = Connection::open(fake.file()).unwrap();
    file.execute("UPDATE people SET space = 1000", []).unwrap();
    let big = a_note("x", &[("photo-1", 600), ("photo-2", 600)]);
    let says = phone.says(Method::PUT, "notes/note-one-1", Some(big)).await;
    let says: Value = says.json().await.unwrap();
    assert!(says["why"].as_str().unwrap().contains("no room"), "{says}");
    assert_eq!(phone.where_is("note-one-1").await, "unknown");
    let most = a_note(&"é".repeat(10_000), &[]);
    file.execute("UPDATE people SET space = 100000", [])
        .unwrap();
    let says = phone
        .says(Method::PUT, "notes/note-one-1", Some(most))
        .await;
    assert_eq!(says.json::<Value>().await.unwrap()["says"], "waiting");
}

#[tokio::test]
async fn nobody_sees_or_fetches_anybody_elses_note() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let mut shop = Computer::new(&fake, "Kafei").await;
    let phone = Browser::of(&fake, &mut inn).await;
    let other = Browser::of(&fake, &mut shop).await;
    phone
        .sends_note("note-one-1", "Shirt", &[("photo-1", b"photo")])
        .await;

    assert!(shop.next_note().await.is_none());
    assert!(!shop.got("note-one-1").await);
    let file = format!("{QUICK}/note-one-1/photo-1");
    let file = shop.asks(Method::GET, &file, None).await;
    assert_eq!(file.status(), StatusCode::NOT_FOUND);
    assert_eq!(other.where_is("note-one-1").await, "unknown");
    assert_eq!(
        other.takes_back("note-one-1").await,
        json!({ "says": "gone" })
    );
    assert_eq!(phone.where_is("note-one-1").await, "waiting");
}

#[tokio::test]
async fn without_a_website_there_is_no_code() {
    let fake = Fake::start_with(|astral| astral.with_site(None)).await;
    let inn = Computer::new(&fake, "Anju").await;
    let code = inn.asks(Method::POST, PHONE_CODE, None).await;
    assert_eq!(code.status(), StatusCode::SERVICE_UNAVAILABLE);
    for path in ["/", "/site/me", "/site/sign-in?name=x&kind=phone"] {
        let there = Client::new().get(fake.site(path)).send().await.unwrap();
        assert_eq!(there.status(), StatusCode::NOT_FOUND, "{path}");
    }
}
