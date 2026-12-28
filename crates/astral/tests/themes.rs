//! Themes as they go from one computer to the next one and to the website.

mod fake;
mod phone;

use std::io::Cursor;

use fake::Fake;
use image::{ImageFormat, Rgb, RgbImage};
use phone::{Browser, Computer};
use reqwest::{Client, Method, StatusCode};
use rusqlite::Connection;
use serde_json::{Value, json};
use shared::{THEMES, Theme, ThemeChanged, Uploaded, WALLPAPERS, WORN, Wallpaper, fingerprint};

const SEA: &str = "k3f9a7c1k3f9a7c1";
const HILL: &str = "a111111111111111";

fn picture(colour: u8, wide: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let picture = RgbImage::from_pixel(wide, 20, Rgb([colour, 0, 0]));
    picture.write_to(&mut bytes, ImageFormat::Jpeg).unwrap();
    bytes.into_inner()
}

fn there(small: &[u8], large: &[u8]) -> Value {
    json!({ "says": "there", "small": fingerprint(small), "large": fingerprint(large) })
}

fn keep(key: &str, from: Value, name: &str, wallpaper: Value) -> Value {
    json!({ "do": "keep", "key": key, "from": from, "words": { "name": name },
        "wallpaper": wallpaper })
}

fn not_sent() -> Value {
    json!({ "says": "not-sent" })
}

impl Computer<'_> {
    async fn changes(&self, change: Value) -> ThemeChanged {
        let changed = self.asks(Method::POST, THEMES, Some(change)).await;
        assert_eq!(changed.status(), StatusCode::OK);
        changed.json().await.unwrap()
    }

    /// Done, and what it is now.
    async fn done(&self, change: Value) -> Value {
        let changed = serde_json::to_value(self.changes(change).await).unwrap();
        assert_eq!(changed["says"], "done", "{changed}");
        changed["now"].clone()
    }

    async fn uploads(&self, key: &str, which: &str, bytes: &[u8]) -> Uploaded {
        let to = format!("{THEMES}/{key}/{which}/{}", fingerprint(bytes));
        let put = Client::new().put(self.fake.url(&to)).body(bytes.to_vec());
        let put = put.bearer_auth(&self.key).send().await.unwrap();
        assert_eq!(put.status(), StatusCode::OK);
        put.json().await.unwrap()
    }

    async fn reads(&self, key: &str) -> Theme {
        let path = format!("{THEMES}/{key}");
        let theme = self.asks(Method::GET, &path, None).await;
        theme.json().await.unwrap()
    }

    /// With both of its pictures.
    async fn keeps_whole(&self, key: &str, from: Value, small: &[u8], large: &[u8]) -> Value {
        let change = keep(key, from, "Night Sea", there(small, large));
        let missing = vec![fingerprint(small), fingerprint(large)];
        let asked = self.changes(change.clone()).await;
        assert_eq!(asked, ThemeChanged::Send { missing });
        for (which, bytes) in [("small", small), ("large", large)] {
            let version = fingerprint(bytes);
            let up = self.uploads(key, which, bytes).await;
            assert_eq!(up, Uploaded::Done { version });
        }
        self.done(change).await
    }
}

#[tokio::test]
async fn a_theme_is_there_on_the_next_computer() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    assert_eq!(inn.themes().await.themes, []);
    let now = inn
        .done(keep(SEA, json!(null), "Night Sea", not_sent()))
        .await;

    let mut kitchen = inn.another("Kitchen").await;
    for computer in [&mut inn, &mut kitchen] {
        let themes = computer.themes().await;
        assert_eq!(themes.you, computer.id);
        assert!(!themes.wallpapers);
        assert_eq!((&*themes.themes[0].key, themes.themes.len()), (SEA, 1));
        assert_eq!(now["mark"], themes.themes[0].mark);
    }
    let theme = kitchen.reads(SEA).await;
    assert_eq!(theme.words, json!({ "name": "Night Sea" }));
    let stranger = Computer::new(&fake, "Kafei").await;
    let path = format!("{THEMES}/{SEA}");
    let theirs = stranger.asks(Method::GET, &path, None).await;
    assert_eq!(theirs.status(), StatusCode::NOT_FOUND);

    kitchen
        .done(json!({ "do": "delete", "key": SEA, "from": now }))
        .await;
    let themes = inn.themes().await;
    assert_eq!(
        (themes.themes.len(), themes.gone),
        (0, vec![SEA.to_string()])
    );
    let back = inn.changes(keep(SEA, now, "Night Sea 2", not_sent()));
    assert_eq!(back.await, ThemeChanged::Gone);
}

#[tokio::test]
async fn whoever_has_not_seen_the_last_change_changes_nothing() {
    let fake = Fake::start().await;
    let inn = Computer::new(&fake, "Anju").await;
    let first = inn.done(keep(SEA, json!(null), "one", not_sent())).await;
    let second = inn.done(keep(SEA, first.clone(), "two", not_sent())).await;
    for change in [
        keep(SEA, first.clone(), "three", not_sent()),
        keep(SEA, json!(null), "three", not_sent()),
        json!({ "do": "delete", "key": SEA, "from": first }),
    ] {
        let changed = serde_json::to_value(inn.changes(change).await).unwrap();
        assert_eq!(changed, json!({ "says": "other", "now": second }));
    }
    // The same once more, as when the answer never came.
    assert_eq!(inn.done(keep(SEA, first, "two", not_sent())).await, second);
    assert_eq!(inn.reads(SEA).await.words["name"], "two");
}

#[tokio::test]
async fn the_one_that_was_picked_last_is_worn() {
    let fake = Fake::start().await;
    let inn = Computer::new(&fake, "Anju").await;
    let wear = |picked: i64, name: &str| {
        json!({ "do": "wear", "picked": picked, "words": { "name": name },
            "wallpaper": not_sent() })
    };
    inn.done(wear(1000, "Hill")).await;
    inn.changes(wear(900, "Older")).await;
    assert_eq!(inn.reads(WORN).await.words["name"], "Hill");
    // A clock that runs ahead doesn't win for good.
    inn.done(wear(i64::MAX, "Ahead")).await;
    let now = millis() + 60_000;
    inn.done(wear(now, "Later")).await;
}

fn millis() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_millis() as i64
}

#[tokio::test]
async fn no_wallpaper_is_there_until_that_is_turned_on() {
    let fake = Fake::start().await;
    let inn = Computer::new(&fake, "Anju").await;
    let (small, large) = (picture(1, 30), picture(1, 60));
    let now = inn.done(keep(SEA, json!(null), "Night Sea", there(&small, &large)));
    let now = now.await;
    assert_eq!(now["large"], json!(null));
    assert_eq!(inn.reads(SEA).await.wallpaper, Wallpaper::NotSent);
    let up = inn.uploads(SEA, "small", &small).await;
    assert!(matches!(up, Uploaded::Wrong { .. }));
    assert_eq!(fake.bucket.names().len(), 0);

    inn.done(json!({ "do": "wallpapers", "on": true })).await;
    let now = inn.keeps_whole(SEA, now, &small, &large).await;
    assert_eq!(now["large"], fingerprint(&large));
    fake.until_bucket_has(2).await;
    for bytes in fake.bucket.files.lock().unwrap().values() {
        assert_ne!(bytes[..2], small[..2]);
    }
    let path = format!("{WALLPAPERS}/{}", fingerprint(&large));
    let got = inn.asks(Method::GET, &path, None).await;
    assert_eq!(got.headers()["content-type"], "image/jpeg");
    assert_eq!(got.bytes().await.unwrap(), large);
    let stranger = Computer::new(&fake, "Kafei").await;
    let theirs = stranger.asks(Method::GET, &path, None).await;
    assert_eq!(theirs.status(), StatusCode::NOT_FOUND);

    inn.done(json!({ "do": "wallpapers", "on": false })).await;
    let theme = inn.reads(SEA).await;
    assert_eq!(theme.wallpaper, Wallpaper::NotSent);
    assert_eq!(theme.words["name"], "Night Sea");
    fake.until_bucket_has(0).await;
}

#[tokio::test]
async fn a_picture_stays_as_long_as_one_theme_has_it() {
    let fake = Fake::start().await;
    let inn = Computer::new(&fake, "Anju").await;
    inn.done(json!({ "do": "wallpapers", "on": true })).await;
    let (small, large) = (picture(1, 30), picture(1, 60));
    let sea = inn.keeps_whole(SEA, json!(null), &small, &large).await;
    // It's there already, so nothing is asked for.
    let hill = keep(HILL, json!(null), "Hill", there(&small, &large));
    let hill = inn.done(hill).await;
    inn.done(json!({ "do": "delete", "key": SEA, "from": sea }))
        .await;
    let path = format!("{WALLPAPERS}/{}", fingerprint(&small));
    let got = inn.asks(Method::GET, &path, None).await;
    assert_eq!(got.status(), StatusCode::OK);

    // Another picture in its place, and only that one is left.
    let (new_small, new_large) = (picture(9, 30), picture(9, 60));
    inn.keeps_whole(HILL, hill, &new_small, &new_large).await;
    let got = inn.asks(Method::GET, &path, None).await;
    assert_eq!(got.status(), StatusCode::NOT_FOUND);
    fake.until_bucket_has(2).await;
}

#[tokio::test]
async fn odd_pictures_and_themes_are_not_taken() {
    let fake = Fake::start().await;
    let inn = Computer::new(&fake, "Anju").await;
    inn.done(json!({ "do": "wallpapers", "on": true })).await;
    let mut tells = picture(1, 30);
    // What a camera writes in front: that it has details of the picture.
    let exif = [&[0xFF, 0xE1, 0, 16][..], b"Exif\0\0II*\0\x08\0\0\0"].concat();
    tells.splice(2..2, exif);
    let wide = picture(1, 2561);
    for bytes in [fake::buckets::DOT, b"no picture", &tells, &wide] {
        let up = inn.uploads(SEA, "small", bytes).await;
        assert!(matches!(up, Uploaded::Wrong { .. }), "{up:?}");
    }
    let long = "x".repeat(16 * 1024);
    for change in [
        keep("worn", json!(null), "x", not_sent()),
        keep("../../etc/passwd", json!(null), "x", not_sent()),
        keep(SEA, json!(null), &long, not_sent()),
        json!({ "do": "keep", "key": SEA, "from": null, "words": 5, "wallpaper": not_sent() }),
    ] {
        let changed = inn.changes(change).await;
        assert!(matches!(changed, ThemeChanged::No { .. }), "{changed:?}");
    }
    assert_eq!(fake.bucket.names().len(), 0);
}

#[tokio::test]
async fn no_room_for_a_picture_is_said() {
    let fake = Fake::start().await;
    let inn = Computer::new(&fake, "Anju").await;
    inn.done(json!({ "do": "wallpapers", "on": true })).await;
    let file = Connection::open(fake.file()).unwrap();
    file.execute("UPDATE people SET space = 100", []).unwrap();
    let up = inn.uploads(SEA, "small", &picture(1, 30)).await;
    assert!(
        matches!(&up, Uploaded::Wrong { why } if why.contains("no room")),
        "{up:?}"
    );
    // The theme itself still comes.
    inn.done(keep(SEA, json!(null), "Night Sea", not_sent()))
        .await;
}

#[tokio::test]
async fn nothing_a_theme_says_can_be_read_where_it_lies() {
    let fake = Fake::start().await;
    let inn = Computer::new(&fake, "Anju").await;
    inn.done(keep(SEA, json!(null), "A secret sea", not_sent()))
        .await;
    for ends in ["db", "db-wal"] {
        let file = std::fs::read(fake.file().with_extension(ends)).unwrap();
        let what = b"secret sea";
        let holds = file.windows(what.len()).any(|part| part == what);
        assert!(!holds, "{ends}");
    }
}

#[tokio::test]
async fn the_website_wears_what_bombers_wears_or_its_own() {
    let fake = Fake::start().await;
    let mut inn = Computer::new(&fake, "Anju").await;
    let phone = Browser::of(&fake, &mut inn).await;
    let look = phone.sees("look").await;
    assert_eq!(look, json!({ "worn": null, "themes": [] }));
    let mut news = phone.listens().await;
    news.next().await;

    inn.done(
        json!({ "do": "wear", "picked": 5, "words": { "name": "Hill" },
        "wallpaper": { "says": "none" } }),
    )
    .await;
    assert_eq!(news.next().await, json!({ "says": "look" }));
    inn.done(keep(SEA, json!(null), "Night Sea", not_sent()))
        .await;
    let look = phone.sees("look").await;
    assert_eq!(look["worn"]["words"]["name"], "Hill");
    assert_eq!(look["themes"][0]["name"], "Night Sea");
    assert_eq!(look["themes"][0]["key"], SEA);
    let theme = phone.sees(&format!("themes/{SEA}")).await;
    assert_eq!(theme["words"]["name"], "Night Sea");

    for (own, said) in [
        (format!("own-{SEA}"), StatusCode::NO_CONTENT),
        (format!("own-{HILL}"), StatusCode::NOT_FOUND),
        ("Night Sea".to_string(), StatusCode::BAD_REQUEST),
        ("tokyo-night".to_string(), StatusCode::NO_CONTENT),
    ] {
        let answer = phone.says(Method::POST, "me/own", Some(json!({ "own": own })));
        assert_eq!(answer.await.status(), said, "{own}");
    }
    assert_eq!(phone.sees("me").await["own"], "tokyo-night");
}
