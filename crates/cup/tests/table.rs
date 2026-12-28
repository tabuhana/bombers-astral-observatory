//! A real Astral and a real `cup` for each person, all friends, for trying a game's own
//! side. To start it: `cargo test -p cup --test table`, with other names after `--`.
//! Bombers can be tried with it too: started with `CUP_HOME` and `CUP_ASTRAL` as somebody's
//! `home` and `astral` say, it meets that person's `cup`. `site` is the website, with the
//! page from the folder `TEST_PAGE` if that is given.
//!
//! In, a line each:
//!   {"who":"Anju","play":{"do":"watch"}}
//!   {"who":"Anju","do":"cut"}      the line breaks. `pull`: nothing passes. `mend`: it's back
//!   {"who":"Anju","do":"close"}    their program closes. `open`: it's there again
//!   {"do":"stop"}                  Astral stops. `start`: it's there again
//! Out, a line each, after what `cup` says while everyone signs in, which isn't JSON:
//!   {"site":"http://localhost:...","people":[{"name":"Anju","id":"...","home":"...",
//!    "astral":"..."}]}           once, when everyone is there
//!   {"who":"Anju","heard":{"says":"line","connected":true}}
//!   {"who":"Anju","closed":true}   their `cup` closed the pipe
//!   {"did":"cut"}                  after each `do`
//!   {"wrong":"..."}
//! It ends, with everything in it, when what comes in ends.

mod computer;
#[path = "../../astral/tests/fake/mod.rs"]
mod fake;

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use computer::{Cable, Computer, Is};
use cup::{Act, Program};
use fake::{Fake, Stopped};
use serde::Deserialize;
use serde_json::{Value, json};
use shared::Play;
use tokio::io::{AsyncBufReadExt, BufReader, stdin};
use tokio::task::JoinHandle;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    who: Option<String>,
    play: Option<Play>,
    #[serde(rename = "do")]
    act: Option<String>,
}

struct Person {
    computer: Computer,
    cable: Cable,
    program: Option<(Arc<Program>, JoinHandle<()>)>,
}

enum Server {
    On(Fake),
    Off(Stopped),
}

#[tokio::main]
async fn main() -> Result<()> {
    let names: Vec<_> = std::env::args().skip(1).collect();
    let names = match names.is_empty() {
        true => ["Anju", "Kafei", "Cremia"].map(String::from).to_vec(),
        false => names,
    };
    let fake = Fake::start().await;
    let mut people = BTreeMap::<String, Person>::new();
    let mut told = Vec::new();
    for (number, name) in names.iter().enumerate() {
        let discord = (number + 100).to_string();
        *fake.discord.who.lock().unwrap() = Some((discord.clone(), name.clone()));
        let cable = Cable::to(&fake).await;
        let computer = Computer::new(&cable.address);
        computer.on().await;
        let code = computer.cup.friends().await?.code;
        for (friend, other) in &people {
            other.computer.cup.add(&code).await?;
            computer.cup.act(Act::Accept, friend).await?;
        }
        let known = fake.store.find(discord).await?.context("not signed up")?;
        told.push(json!({
            "name": name,
            "id": known.id,
            "home": computer.cup.home.folder,
            "astral": cable.address,
        }));
        let person = Person {
            computer,
            cable,
            program: None,
        };
        people.insert(name.clone(), person);
    }
    tell(json!({ "site": fake.site("/"), "people": told }));
    for (name, person) in &mut people {
        person.open(name).await?;
    }

    let mut server = Some(Server::On(fake));
    let mut lines = BufReader::new(stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        if let Err(why) = does(&line, &mut people, &mut server).await {
            tell(json!({ "wrong": format!("{why:#}") }));
        }
    }
    Ok(())
}

async fn does(
    line: &str,
    people: &mut BTreeMap<String, Person>,
    server: &mut Option<Server>,
) -> Result<()> {
    let asked: Asked = serde_json::from_str(line)?;
    let Some(name) = asked.who else {
        let act = asked.act.context("nothing to do")?;
        let next = match (act.as_str(), server.take()) {
            ("stop", Some(Server::On(fake))) => Server::Off(fake.stop()),
            ("start", Some(Server::Off(stopped))) => Server::On(stopped.start().await),
            (_, before) => {
                *server = before;
                bail!("can't {act} now");
            }
        };
        *server = Some(next);
        tell(json!({ "did": act }));
        return Ok(());
    };
    let person = people.get_mut(&name).context("nobody has that name")?;
    if let Some(play) = asked.play {
        let (program, _) = person.program.as_ref().context("their program is closed")?;
        program.say(&play).await?;
    }
    if let Some(act) = asked.act {
        match act.as_str() {
            "cut" => person.cable.is(Is::Cut),
            "pull" => person.cable.is(Is::Pulled),
            "mend" => person.cable.is(Is::In),
            "open" => person.open(&name).await?,
            "close" => person.close(),
            _ => bail!("can't {act}"),
        }
        tell(json!({ "did": act }));
    }
    Ok(())
}

impl Person {
    async fn open(&mut self, name: &str) -> Result<()> {
        self.close();
        let program = Program::open(&self.computer.cup.home).await?;
        let program = Arc::new(program.context("their cup is off")?);
        let (hears, who) = (program.clone(), name.to_string());
        let hearing = tokio::spawn(async move {
            while let Ok(Some(heard)) = hears.hear().await {
                tell(json!({ "who": who, "heard": heard }));
            }
            tell(json!({ "who": who, "closed": true }));
        });
        self.program = Some((program, hearing));
        Ok(())
    }

    fn close(&mut self) {
        if let Some((_, hearing)) = self.program.take() {
            hearing.abort();
        }
    }
}

fn tell(what: Value) {
    println!("{what}");
}
