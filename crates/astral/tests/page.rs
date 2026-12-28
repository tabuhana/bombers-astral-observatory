//! The website's page on a real Astral, with one computer signed in, for trying the page
//! itself in a browser. To start it, with `TEST_PAGE` as the folder of the page:
//! `cargo test -p astral --test page`.
//!
//! In, a line each, and out what came of it:
//!   {"do":"code"}                     {"code":"http://localhost:.../#..."}
//!   {"do":"digits","digits":"47"}     {"digits":"signed-in"}. Null for "Not me"
//!   {"do":"next"}                     {"next":{...}}, the next quick note, or null
//!   {"do":"got","id":"..."}           {"got":true}
//!   {"do":"devices"}                  {"devices":[...]}
//!   {"do":"sign-out","id":"..."}      {"sign-out":true}
//!   {"do":"theme","theme":{...}}      {"theme":{...}}, as `cup` changes one
//!   {"do":"picture","key":"...","which":"small","file":"..."}
//!   {"do":"room","bytes":1000}        how much they can keep
//! `{"site":"http://localhost:..."}` comes first. It ends when what comes in ends.

mod fake;
mod phone;

use anyhow::{Context, Result, bail};
use fake::Fake;
use phone::Computer;
use reqwest::{Client, Method};
use rusqlite::Connection;
use serde_json::{Value, json};
use shared::{THEMES, fingerprint};
use tokio::io::{AsyncBufReadExt, BufReader, stdin};

#[tokio::main]
async fn main() -> Result<()> {
    let fake = Fake::start().await;
    // Discord says that it's id 7.
    fake.store.join("7".into(), "Anju".into()).await?;
    let mut inn = Computer::of(&fake, "7").await;
    println!("{}", json!({ "site": fake.site("/") }));
    let mut lines = BufReader::new(stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        let answer = match does(&line, &fake, &mut inn).await {
            Ok(answer) => answer,
            Err(why) => json!({ "wrong": format!("{why:#}") }),
        };
        println!("{answer}");
    }
    Ok(())
}

async fn does(line: &str, fake: &Fake, inn: &mut Computer<'_>) -> Result<Value> {
    let asked: Value = serde_json::from_str(line)?;
    let word = |name: &str| asked[name].as_str().with_context(|| format!("no {name}"));
    let act = word("do")?;
    let came = match act {
        "code" => json!(fake.site(&format!("/#{}", inn.code().await))),
        "digits" => {
            let (asking, _) = inn.asked().await;
            json!(inn.says(&asking, asked["digits"].as_str()).await)
        }
        "next" => json!(inn.next_note().await),
        "got" => json!(inn.got(word("id")?).await),
        "devices" => json!(inn.devices().await),
        "sign-out" => json!(inn.signs_out(word("id")?).await),
        "theme" => {
            let changed = inn.asks(Method::POST, THEMES, Some(asked["theme"].clone()));
            changed.await.json().await?
        }
        "picture" => {
            let bytes = std::fs::read(word("file")?)?;
            let (key, which) = (word("key")?, word("which")?);
            let mark = fingerprint(&bytes);
            let to = fake.url(&format!("{THEMES}/{key}/{which}/{mark}"));
            let put = Client::new().put(to).bearer_auth(&inn.key).body(bytes);
            let said: Value = put.send().await?.json().await?;
            json!({ "mark": mark, "said": said })
        }
        "room" => {
            let room = asked["bytes"].as_i64().context("no bytes")?;
            let file = Connection::open(fake.file())?;
            json!(file.execute("UPDATE people SET space = ?1", [room])?)
        }
        _ => bail!("can't {act}"),
    };
    Ok(json!({ act: came }))
}
