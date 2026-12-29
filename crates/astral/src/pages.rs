//! Tells open pages of the website what changed, and every open line that its device was
//! signed out.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use axum::extract::{Query, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::{Stream, unfold};
use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;
use tokio::sync::broadcast::{self, Receiver, Sender, error::RecvError};
use tokio::time::sleep;

use crate::app::Astral;
use crate::devices::Visitor;
use crate::news::By;
use crate::online::Here;
use crate::quick::Now;
use crate::room::Out;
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

#[derive(Deserialize)]
pub struct Wants {
    /// A page from before there were friends in it doesn't ask.
    #[serde(default)]
    friends: Option<String>,
}

struct Page {
    astral: Arc<Astral>,
    visitor: Visitor,
    wants_friends: bool,
    friends: Option<WithFriends>,
    hears: Receiver<Happened>,
    begun: bool,
    over: bool,
}

enum Heard {
    Page(Says),
    /// A line as it is.
    Friends(String),
}

/// While a page shows friends, whoever looks at it is here.
struct WithFriends {
    astral: Arc<Astral>,
    person: String,
    out: Arc<Out>,
    here: Option<Here>,
    signed_out: bool,
}

impl Drop for WithFriends {
    fn drop(&mut self) {
        self.astral.news.forget(&self.person, &self.out);
        let (astral, here) = (self.astral.clone(), self.here.take());
        let person = std::mem::take(&mut self.person);
        // A phone puts a page away the moment they look at something else.
        let stays = match self.signed_out {
            true => Duration::ZERO,
            false => astral.pace.page_stays,
        };
        let leave = async move {
            sleep(stays).await;
            drop(here);
            astral.news.about(&person);
        };
        // Without one Astral is stopping, and nobody is here any more.
        if let Ok(runtime) = Handle::try_current() {
            runtime.spawn(leave);
        }
    }
}

/// For as long as the page is open.
pub async fn open(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Query(wants): Query<Wants>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let page = Page {
        hears: astral.pages.listen(),
        astral,
        visitor,
        wants_friends: wants.friends.as_deref() == Some("yes"),
        friends: None,
        begun: false,
        over: false,
    };
    let says = unfold(page, async |mut page| {
        let line = page.next().await?;
        Some((Ok(Event::default().data(line)), page))
    });
    Sse::new(says).keep_alive(KeepAlive::default())
}

impl Page {
    async fn next(&mut self) -> Option<String> {
        if self.over {
            return None;
        }
        let says = match self.begun {
            true => match self.hear().await? {
                Heard::Friends(line) => return Some(line),
                Heard::Page(says) => says,
            },
            // It may have been signed out just before this listened.
            false if !self.still_on().await => Says::SignedOut,
            false => {
                self.show_friends().await?;
                Says::Hello
            }
        };
        self.begun = true;
        self.over = matches!(says, Says::SignedOut);
        if self.over
            && let Some(friends) = &mut self.friends
        {
            friends.signed_out = true;
        }
        Some(serde_json::to_string(&says).expect("only words"))
    }

    /// None when it didn't work, and then the page tries again.
    async fn show_friends(&mut self) -> Option<()> {
        if !self.wants_friends {
            return Some(());
        }
        let (astral, me) = (&self.astral, &self.visitor.person.id);
        let out = Arc::new(Out::default());
        let here = astral.online.arrive(me);
        astral.news.about(me);
        // From here on it is put away again, whatever happens.
        self.friends = Some(WithFriends {
            astral: astral.clone(),
            person: me.clone(),
            out: out.clone(),
            here: Some(here),
            signed_out: false,
        });
        let watched = astral.watch(me, &self.visitor.id, &out, By::Page).await;
        watched
            .inspect_err(|error| eprintln!("page: {error:#}"))
            .ok()
    }

    /// None once it can't keep up, and then the page begins again.
    async fn hear(&mut self) -> Option<Heard> {
        let out = self.friends.as_ref().map(|friends| friends.out.clone());
        let friends = async {
            match &out {
                Some(out) => out.next().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            line = friends => line.map(Heard::Friends),
            says = self.hear_page() => says.map(Heard::Page),
        }
    }

    async fn hear_page(&mut self) -> Option<Says> {
        loop {
            let left = self.left();
            let happened = tokio::select! {
                happened = self.hears.recv() => happened,
                () = sleep(left) => match self.still_on().await {
                    true => continue,
                    false => return Some(Says::SignedOut),
                },
            };
            match happened {
                Ok(Happened::SignedOut { device }) if device == self.visitor.id => {
                    return Some(Says::SignedOut);
                }
                Ok(Happened::Look { person }) if person == self.visitor.person.id => {
                    return Some(Says::Look);
                }
                Ok(Happened::Note { person, id, now }) if person == self.visitor.person.id => {
                    return Some(Says::Note { id, now });
                }
                Ok(_) => {}
                // It missed some, so it asks for everything again.
                Err(RecvError::Lagged(_)) if self.friends.is_some() => return None,
                Err(RecvError::Lagged(_)) => return Some(Says::Hello),
                Err(RecvError::Closed) => return Some(Says::SignedOut),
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
