//! `cup on` for a screen: what it has to show and what it's asked, a line of JSON each.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt};
use tokio::sync::Mutex;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::Cup;
use crate::on::{Guest, How, NotOn, On};

#[derive(Debug, Serialize)]
#[serde(tag = "now", rename_all = "kebab-case")]
enum Told<'a> {
    Browser {
        address: &'a str,
    },
    Name {
        suggested: Option<&'a str>,
        why: Option<&'a str>,
    },
    On {
        name: &'a str,
        new: bool,
    },
    Not {
        why: Why,
        text: String,
    },
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum Why {
    Known(NotOn),
    Other(&'static str),
}

#[derive(Deserialize)]
struct Picked {
    name: String,
}

struct Screen<'a> {
    says: &'a (dyn Fn(String) + Sync),
    signs_in: bool,
    picks: Mutex<UnboundedReceiver<String>>,
}

impl Screen<'_> {
    fn tell(&self, told: &Told) {
        (self.says)(serde_json::to_string(told).expect("only words"));
    }
}

impl Guest for Screen<'_> {
    fn is_there(&self) -> bool {
        self.signs_in
    }

    fn browser(&self, page: &str) {
        self.tell(&Told::Browser { address: page });
    }

    async fn name(&self, suggested: Option<&str>, why: Option<&str>) -> Result<Option<String>> {
        self.tell(&Told::Name { suggested, why });
        let line = self.picks.lock().await.recv().await;
        let picked = serde_json::from_str::<Picked>(&line.context("The screen closed.")?);
        // What isn't an answer is no name either.
        Ok(Some(picked.map(|picked| picked.name).unwrap_or_default()))
    }
}

impl Cup {
    /// Whether it's on. Stops as soon as `hears` ends. Without `signs_in` it never opens
    /// a browser. `with` is the program it goes off with.
    pub async fn on_in_lines(
        &self,
        hears: impl AsyncBufRead + Unpin,
        says: &(dyn Fn(String) + Sync),
        signs_in: bool,
        with: Option<u32>,
    ) -> bool {
        let (sends, picks) = unbounded_channel();
        let picks = Mutex::new(picks);
        let screen = Screen {
            says,
            signs_in,
            picks,
        };
        let went = tokio::select! {
            went = self.on_with(&screen, with) => went,
            () = pass_on(hears, sends) => return false,
        };
        match &went {
            Ok(On { name, how }) => {
                let new = *how == How::New;
                screen.tell(&Told::On { name, new });
            }
            Err(error) => {
                let known = error.downcast_ref::<NotOn>().copied();
                screen.tell(&Told::Not {
                    why: known.map_or(Why::Other("failed"), Why::Known),
                    text: known.map_or_else(|| format!("{error:#}"), |not| format!("{not}.")),
                });
            }
        }
        went.is_ok()
    }
}

async fn pass_on(mut hears: impl AsyncBufRead + Unpin, sends: UnboundedSender<String>) {
    let mut line = String::new();
    while matches!(hears.read_line(&mut line).await, Ok(1..)) {
        if sends.send(std::mem::take(&mut line)).is_err() {
            return;
        }
    }
}
