//! Tells open pages of the website what changed, and every open line that its device was
//! signed out.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::{Stream, unfold};
use serde::Serialize;
use tokio::sync::broadcast::{self, Receiver, Sender, error::RecvError};
use tokio::time::sleep;

use crate::app::Astral;
use crate::devices::Visitor;
use crate::quick::Now;
use crate::store::now;

const MOST_WAITING: usize = 256;

#[derive(Debug, Clone)]
pub enum Happened {
    SignedOut {
        device: String,
    },
    /// Something about how their pages look.
    Look {
        person: String,
    },
    Note {
        person: String,
        id: String,
        now: Now,
    },
}

pub struct Pages(Sender<Happened>);

impl Default for Pages {
    fn default() -> Self {
        Self(broadcast::channel(MOST_WAITING).0)
    }
}

impl Pages {
    pub fn tell(&self, happened: Happened) {
        // Nobody may be there to hear it.
        let _ = self.0.send(happened);
    }

    pub fn listen(&self) -> Receiver<Happened> {
        self.0.subscribe()
    }
}

/// Returns once this device is signed out. Being on counts as using its key.
pub async fn until_signed_out(astral: &Astral, device: &str, mut hears: Receiver<Happened>) {
    loop {
        // Also at first: it may have happened just before this listened.
        if !matches!(astral.store.still_on(device.to_string()).await, Ok(true)) {
            return;
        }
        let again = sleep(astral.pace.using);
        tokio::pin!(again);
        loop {
            tokio::select! {
                () = &mut again => break,
                happened = hears.recv() => match happened {
                    Ok(Happened::SignedOut { device: out }) if out == device => return,
                    Ok(_) => {}
                    Err(RecvError::Lagged(_)) => break,
                    Err(RecvError::Closed) => return,
                },
            }
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
enum Says {
    Hello,
    Look,
    Note { id: String, now: Now },
    SignedOut,
}

struct Page {
    astral: Arc<Astral>,
    visitor: Visitor,
    hears: Receiver<Happened>,
    begun: bool,
    over: bool,
}

/// For as long as the page is open.
pub async fn open(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let page = Page {
        hears: astral.pages.listen(),
        astral,
        visitor,
        begun: false,
        over: false,
    };
    let says = unfold(page, async |mut page| {
        let says = page.next().await?;
        let line = serde_json::to_string(&says).expect("only words");
        Some((Ok(Event::default().data(line)), page))
    });
    Sse::new(says).keep_alive(KeepAlive::default())
}

impl Page {
    async fn next(&mut self) -> Option<Says> {
        if self.over {
            return None;
        }
        let says = match self.begun {
            true => self.hear().await,
            // It may have been signed out just before this listened.
            false if !self.still_on().await => Says::SignedOut,
            false => Says::Hello,
        };
        self.begun = true;
        self.over = matches!(says, Says::SignedOut);
        Some(says)
    }

    async fn hear(&mut self) -> Says {
        loop {
            let left = self.left();
            let happened = tokio::select! {
                happened = self.hears.recv() => happened,
                () = sleep(left) => match self.still_on().await {
                    true => continue,
                    false => return Says::SignedOut,
                },
            };
            match happened {
                Ok(Happened::SignedOut { device }) if device == self.visitor.id => {
                    return Says::SignedOut;
                }
                Ok(Happened::Look { person }) if person == self.visitor.person.id => {
                    return Says::Look;
                }
                Ok(Happened::Note { person, id, now }) if person == self.visitor.person.id => {
                    return Says::Note { id, now };
                }
                Ok(_) => {}
                // It missed some, so it asks for everything again.
                Err(RecvError::Lagged(_)) => return Says::Hello,
                Err(RecvError::Closed) => return Says::SignedOut,
            }
        }
    }

    async fn still_on(&self) -> bool {
        let device = self.visitor.id.clone();
        matches!(self.astral.store.still_on(device).await, Ok(true))
    }

    fn left(&self) -> Duration {
        let ends = self.visitor.until.zip(now().ok());
        let ends = ends.map(|(until, now)| Duration::from_secs((until - now).max(0) as u64));
        ends.map_or(self.astral.pace.using, |ends| {
            ends.min(self.astral.pace.using)
        })
    }
}
