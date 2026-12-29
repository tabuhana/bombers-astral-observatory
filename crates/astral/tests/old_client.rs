//! A real Astral with made-up people who came over from today's server, for trying the old
//! client on it. To start it: `cargo test -p astral --test old_client`.
//!
//! First it says where it is and who is there. Anju, Kafei and Cremia have an `old`, Sakon
//! has none. All are friends of Anju's, and Anju and Kafei have written to each other.
//!   {"astral":"http://127.0.0.1:...","people":[{"name":"Anju","id":"...","old":"..."}]}
//! Discord is a pretend one that says yes at once. It's Anju who signs in, until:
//!   {"do":"signs-in","who":"Kafei"}   anybody else is new, and picks a name
//!
//! In, a line each, and out what came of it. `who` is there from the first time they are
//! asked to do something, and friends see it:
//!   {"do":"says","who":"Kafei","what":{...}}        a `Do`, as in `shared/src/messages.rs`
//!   {"do":"looks","who":"Kafei","what":{...}}       a `LookUp`, the same way
//!   {"do":"changes","who":"Kafei","what":{...}}     a `Change`, as in `friends.rs` there
//!   {"do":"status","who":"Kafei","what":"away"}
//!   {"do":"picture","who":"Kafei","file":"..."}     gives the `version` for a `Write`'s `with`
//!   {"do":"file","who":"Kafei","file":"..."}        the same
//!   {"do":"calls","who":"Kafei","friend":"..."}     rings and hangs up
//!   {"do":"heard","who":"Kafei"}                    what they heard since the last time
//!   {"do":"goes","who":"Kafei"}
//!   {"do":"signs-out","who":"Anju"}                 on every computer: the next is a 401
//!   {"do":"copied","is":false}                      as before the copy, for `/old`. true at first
//!   {"do":"stops"}                                  every line drops, and nothing answers
//!   {"do":"starts"}                                 again, with the same data and address
//! It ends when what comes in ends.

mod fake;
mod there;

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use fake::{Fake, Stopped};
use reqwest::Client;
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use shared::{Call, MESSAGE_FILES, MESSAGE_PICTURES, STATUS, ToAstral};
use there::{Here, There, account};
use tokio::io::{AsyncBufReadExt, BufReader, stdin};

const PEOPLE: [&str; 4] = ["Anju", "Kafei", "Cremia", "Sakon"];

#[tokio::main]
async fn main() -> Result<()> {
    let mut there = There::new();
    for person in &mut there.people {
        let (first, rest) = person.name.split_at(1);
        person.name = first.to_uppercase() + rest;
    }
    there.write("anju", "kafei", "The mask is ready");
    there.write("kafei", "anju", "Thank you <@anju>!");
    let fake = Fake::start().await;
    there.run(&fake).await;
    let sakon = fake.store.join(discord("Sakon"), "Sakon".to_string());
    let sakon = sakon.await?;
    let befriend = "INSERT INTO friends (person, friend, since) VALUES (?1, ?2, 7), (?2, ?1, 7)";
    let anju = account(&fake, "anju").await;
    Connection::open(fake.file())?.execute(befriend, [&anju.id, &sakon.id])?;
    signs_in(&fake, "Anju");

    let mut people = Vec::new();
    for name in PEOPLE {
        let id = account(&fake, &name.to_lowercase()).await.id;
        let old = there.people.iter().find(|one| one.name == name);
        people.push(json!({ "name": name, "id": id, "old": old.map(|one| &one.id) }));
    }
    println!("{}", json!({ "astral": fake.url(""), "people": people }));

    let mut astral = Try {
        on: Some(fake),
        off: None,
        here: HashMap::new(),
    };
    let mut lines = BufReader::new(stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        let answer = match astral.does(&line).await {
            Ok(answer) => answer,
            Err(why) => json!({ "wrong": format!("{why:#}") }),
        };
        println!("{answer}");
    }
    Ok(())
}

fn discord(name: &str) -> String {
    format!("{}'s Discord", name.to_lowercase())
}

fn signs_in(fake: &Fake, name: &str) {
    *fake.discord.who.lock().unwrap() = Some((discord(name), name.to_string()));
}

struct Try {
    on: Option<Fake>,
    off: Option<Stopped>,
    here: HashMap<String, Here>,
}

impl Try {
    async fn does(&mut self, line: &str) -> Result<Value> {
        let asked: Value = serde_json::from_str(line)?;
        let word = |name: &str| asked[name].as_str().with_context(|| format!("no {name}"));
        let act = word("do")?;
        match act {
            "stops" => {
                self.here.clear();
                self.off = Some(self.on.take().context("it's off")?.stop());
                return Ok(json!({ act: true }));
            }
            "starts" => {
                self.on = Some(self.off.take().context("it's on")?.start().await);
                return Ok(json!({ act: true }));
            }
            _ => {}
        }
        let fake = self.on.as_ref().context("it's off")?;
        if act == "copied" {
            let is = asked["is"].as_bool().context("is it?")?;
            Connection::open(fake.file())?.execute("UPDATE old_server SET whole = ?1", [is])?;
            return Ok(json!({ act: is }));
        }
        let who = word("who")?;
        match act {
            "signs-in" => {
                signs_in(fake, who);
                return Ok(json!({ act: true }));
            }
            "signs-out" => {
                self.here.remove(who);
                let person = account(fake, &who.to_lowercase()).await.id;
                let gone = "DELETE FROM sessions WHERE person = ?1";
                let gone = Connection::open(fake.file())?.execute(gone, [person])?;
                return Ok(json!({ act: gone }));
            }
            "goes" => return Ok(json!({ act: self.here.remove(who).is_some() })),
            _ => {}
        }
        if !self.here.contains_key(who) {
            if !PEOPLE.contains(&who) {
                bail!("nobody is called {who}");
            }
            let here = Here::new(fake, &who.to_lowercase()).await;
            self.here.insert(who.to_string(), here);
        }
        let here = self.here.get_mut(who).context("they aren't here")?;
        let web = Client::new();
        let came = match act {
            "says" => {
                let what = read(&asked["what"])?;
                json!(here.asks(|ask| ToAstral::Do { ask, what }).await)
            }
            "looks" => {
                let what = read(&asked["what"])?;
                json!(here.asks(|ask| ToAstral::LookUp { ask, what }).await)
            }
            "changes" => json!(here.changes(fake, read(&asked["what"])?).await),
            "status" => {
                let status = web.post(fake.url(STATUS)).json(&asked["what"]);
                let status = status.bearer_auth(&here.key).send().await?;
                json!(status.status().is_success())
            }
            "picture" | "file" => {
                let to = match act {
                    "picture" => MESSAGE_PICTURES,
                    _ => MESSAGE_FILES,
                };
                let up = web.put(fake.url(to)).body(std::fs::read(word("file")?)?);
                let up = up.bearer_auth(&here.key).send().await?;
                up.error_for_status()?.json().await?
            }
            "calls" => {
                let friend = word("friend")?.to_string();
                let video = false;
                let talk = 1;
                here.says(&ToAstral::Calls { talk, seat: None }).await;
                for call in [Call::Ring { friend, video }, Call::Leave] {
                    here.says(&ToAstral::Call { talk, call }).await;
                }
                here.says(&ToAstral::CallsClosed { talk }).await;
                json!(true)
            }
            "heard" => {
                here.settles().await;
                json!(std::mem::take(&mut here.heard))
            }
            _ => bail!("can't {act}"),
        };
        Ok(json!({ act: came }))
    }
}

fn read<T: DeserializeOwned>(what: &Value) -> Result<T> {
    Ok(serde_json::from_value(what.clone())?)
}
