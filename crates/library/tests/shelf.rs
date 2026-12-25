//! A real Astral with a library of its own, for trying what fetches from it.
//! To start it: `cargo test -p library --test shelf`.
//!
//! In, a line each:
//!   {"put":"C:/games/chess"}              what its manifest.json says goes up
//!   {"put":"C:/outlines","thing":"weather/outlines","version":"1.0.0","bombers":21}
//!   {"back":"game/chess"}                 the newest is taken back
//!   {"breaks_after":20000}                the line breaks once, after this much of a file
//!   {"do":"stop"}                         Astral stops. `start`: it's there again
//! Out, a line each:
//!   {"astral":"http://127.0.0.1:1234","key":"..."}    once, when it's there
//!   {"did":"..."}                         after each line in
//!   {"wrong":"..."}
//! For a `cup` that `cargo build` made, the first line is what `CUP_ASTRAL` and
//! `CUP_LIBRARY_KEY` have to be. It ends, with everything in it, when what comes in ends.

#[path = "../../astral/tests/fake/mod.rs"]
mod fake;

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use astral::{Astral, Pace};
use fake::{Fake, Stopped, reach};
use library::{Library, New, Seal, Typed};
use serde::Deserialize;
use serde_json::{Value, json};
use shared::new_secret;
use tokio::io::{AsyncBufReadExt, BufReader, stdin};

const BY: &str = "a try";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    put: Option<PathBuf>,
    thing: Option<String>,
    version: Option<String>,
    bombers: Option<u32>,
    back: Option<String>,
    breaks_after: Option<usize>,
    #[serde(rename = "do")]
    act: Option<String>,
}

enum Server {
    On(Fake),
    Off(Stopped),
}

#[tokio::main]
async fn main() -> Result<()> {
    let fake = Fake::start_with(at_once).await;
    let mut library = Library {
        bucket: reach(&fake.shelf),
        seal: Seal::new(&new_secret()?)?,
    };
    let astral = format!("http://{}", fake.address);
    tell(json!({ "astral": astral, "key": library.seal.public() }));

    let mut server = Some(Server::On(fake));
    let mut lines = BufReader::new(stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        match does(&line, &mut library, &mut server).await {
            Ok(did) => tell(json!({ "did": did })),
            Err(why) => tell(json!({ "wrong": format!("{why:#}") })),
        }
    }
    Ok(())
}

async fn does(line: &str, library: &mut Library, server: &mut Option<Server>) -> Result<String> {
    let asked: Asked = serde_json::from_str(line)?;
    if let Some(act) = asked.act {
        let next = match (act.as_str(), server.take()) {
            ("stop", Some(Server::On(fake))) => Server::Off(fake.stop()),
            ("start", Some(Server::Off(stopped))) => {
                let fake = stopped.start_with(at_once).await;
                library.bucket = reach(&fake.shelf);
                Server::On(fake)
            }
            (_, before) => {
                *server = before;
                bail!("can't {act} now");
            }
        };
        *server = Some(next);
        return Ok(act);
    }
    let Some(Server::On(fake)) = server else {
        bail!("Astral is stopped");
    };
    if let Some(folder) = asked.put {
        let typed = asked.thing.zip(asked.version);
        let typed = typed.map(|(thing, version)| Typed {
            thing,
            version,
            bombers: asked.bombers.unwrap_or_default(),
        });
        let new = New::read(folder, typed, None)?;
        return library.add(new, BY, |_| {}).await;
    }
    if let Some(thing) = asked.back {
        return library.back(&thing, BY).await;
    }
    let after = asked.breaks_after.context("nothing to do")?;
    fake.library.breaks_after.store(after, Ordering::SeqCst);
    Ok("the next file breaks off".to_string())
}

// What just went up is there right away.
fn at_once(astral: Astral) -> Astral {
    astral.with_pace(Pace {
        list: Duration::ZERO,
        ..Pace::default()
    })
}

fn tell(what: Value) {
    println!("{what}");
}
