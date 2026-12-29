//! Passes what friends write to each other on to every one of their computers.
//! What a message says never goes in the log.

use std::collections::HashMap;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use anyhow::Result;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use shared::{Chat, Do, FromAstral, LookUp, Message, Told};
use tokio::sync::{Mutex, Semaphore, mpsc};
use tokio::time::{Instant, sleep, sleep_until};

use crate::app::Astral;
use crate::call_file::Line;
use crate::chats::as_told_to;
use crate::devices::Visitor;
use crate::news::By;
use crate::room::{Out, text};
use crate::seal::Seal;

const LONGEST_PAGE: usize = 200;
/// How many can be waiting from one computer.
const MOST_WAITING: usize = 256;
/// How much of `Pace::change` can be used up at once.
const AT_ONCE: Duration = Duration::from_secs(10);
/// How long one change waits for its turn.
const LONGEST_WAIT: Duration = Duration::from_secs(5);
/// How many people are looked something up for at once.
const LOOKING: usize = 4;

const NOT_NOW: &str = "Astral has no messages yet.";
const TOO_FAST: &str = "That's too much at once. Wait a moment.";
const NO_CHAT: &str = "That isn't there.";

pub struct Messages {
    /// Without a key there are no messages.
    seal: Option<Arc<Seal>>,
    // So what someone hears last is how it is.
    telling: Mutex<()>,
    looking: Semaphore,
    /// Until when everyone's changes are paid for.
    paid: std::sync::Mutex<HashMap<String, Instant>>,
}

/// What one computer asks. Each kind goes one after another.
pub struct Asks {
    does: mpsc::Sender<(u32, Do)>,
    looks: mpsc::Sender<(u32, LookUp)>,
}

pub struct Asked {
    does: mpsc::Receiver<(u32, Do)>,
    looks: mpsc::Receiver<(u32, LookUp)>,
}

pub fn waiting() -> (Asks, Asked) {
    let (does, to_do) = mpsc::channel(MOST_WAITING);
    let (looks, to_look) = mpsc::channel(MOST_WAITING);
    let asked = Asked {
        does: to_do,
        looks: to_look,
    };
    (Asks { does, looks }, asked)
}

impl Asks {
    pub fn does(&self, out: &Out, ask: u32, what: Do) {
        if self.does.try_send((ask, what)).is_err() {
            answer(out, ask, no(TOO_FAST));
        }
    }

    pub fn looks(&self, out: &Out, ask: u32, what: LookUp) {
        if self.looks.try_send((ask, what)).is_err() {
            answer(out, ask, no(TOO_FAST));
        }
    }
}

impl Messages {
    pub fn new(seal: Option<Arc<Seal>>) -> Self {
        Self {
            seal,
            telling: Mutex::default(),
            looking: Semaphore::new(LOOKING),
            paid: Default::default(),
        }
    }

    pub fn seal(&self) -> Option<&Arc<Seal>> {
        self.seal.as_ref()
    }

    /// When someone's next change can be done, on whichever device of theirs it was. None
    /// when that is too far off.
    fn turn(&self, person: &str, costs: Duration, longest: Duration) -> Option<Instant> {
        let mut all = self.paid.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        all.retain(|_, paid| *paid > now);
        let paid = all.entry(person.to_string()).or_insert(now);
        if *paid + costs > now + AT_ONCE + longest {
            return None;
        }
        *paid += costs;
        Some(paid.checked_sub(AT_ONCE).unwrap_or(now))
    }
}

impl Messages {
    /// False when it would be too long, and then nothing was done.
    async fn waits_turn(&self, person: &str, costs: Duration) -> bool {
        match self.turn(person, costs, LONGEST_WAIT) {
            Some(turn) => sleep_until(turn).await,
            None => return false,
        }
        true
    }
}

/// What friends notice of it only for a moment costs nothing.
fn counts(what: &Do) -> bool {
    !matches!(what, Do::Read { .. } | Do::Writing { .. })
}

fn answer(out: &Out, ask: u32, told: Told) {
    out.sure(text(&FromAstral::Told { ask, told }));
}

fn trouble(error: &anyhow::Error) -> Told {
    eprintln!("messages: {error:#}");
    let why = "Something went wrong on Astral. Try again.".to_string();
    Told::Trouble { why }
}

/// A line that drops halfway doesn't keep the friend from hearing it.
async fn apart(astral: &Arc<Astral>, me: &str, what: Do) -> Told {
    let (astral, me) = (astral.clone(), me.to_string());
    let told = tokio::spawn(async move { astral.does(&me, what).await }).await;
    let told = told.unwrap_or_else(|error| Err(error.into()));
    told.unwrap_or_else(|error| trouble(&error))
}

/// The same as a computer asks over its line, for a browser.
pub async fn from_page(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Json(what): Json<Do>,
) -> Result<Json<Told>, StatusCode> {
    let me = visitor.person.id;
    if counts(&what) && !astral.messages.waits_turn(&me, astral.pace.change).await {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    Ok(Json(apart(&astral, &me, what).await))
}

pub async fn look_from_page(
    State(astral): State<Arc<Astral>>,
    visitor: Visitor,
    Json(what): Json<LookUp>,
) -> Json<Told> {
    let told = astral.looks(visitor.person.id, what).await;
    Json(told.unwrap_or_else(|error| trouble(&error)))
}

/// Does what one computer asks, for as long as its line is open.
pub async fn work(astral: &Arc<Astral>, me: &str, out: &Out, asked: Asked) {
    tokio::join!(
        changes(astral, me, out, asked.does),
        look_ups(astral, me, out, asked.looks),
    );
    std::future::pending().await
}

async fn changes(astral: &Arc<Astral>, me: &str, out: &Out, mut asked: mpsc::Receiver<(u32, Do)>) {
    while let Some((ask, what)) = asked.recv().await {
        if counts(&what) {
            // What a line asks waits here one after another, however long that is.
            while !astral.messages.waits_turn(me, astral.pace.change).await {
                sleep(LONGEST_WAIT).await;
            }
        }
        answer(out, ask, apart(astral, me, what).await);
    }
}

async fn look_ups(astral: &Astral, me: &str, out: &Out, mut asked: mpsc::Receiver<(u32, LookUp)>) {
    while let Some((ask, what)) = asked.recv().await {
        let told = astral.looks(me.to_string(), what).await;
        answer(out, ask, told.unwrap_or_else(|error| trouble(&error)));
    }
}

impl Astral {
    async fn does(&self, me: &str, what: Do) -> Result<Told> {
        let Some(seal) = &self.messages.seal else {
            return Ok(no(NOT_NOW));
        };
        let friend = what.friend().to_string();
        if let Do::Writing { .. } = what {
            if self.store.may_show(me.to_string(), friend.clone()).await? {
                let friend_hears = FromAstral::Writing {
                    friend: me.to_string(),
                };
                self.news.send_to(&friend, &friend_hears);
            }
            return Ok(Told::Done);
        }
        let deletes = matches!(what, Do::Delete { .. });
        let went = self.store.chat(seal.clone(), me.to_string(), what).await?;
        if deletes {
            self.pictures.tidy_soon();
        }
        let changed = match went {
            Ok(changed) => changed,
            Err(why) => return Ok(Told::No { why }),
        };
        let _turn = self.messages.telling.lock().await;
        let hear = [
            (changed.mine, me, friend.as_str()),
            (changed.theirs, &friend, me),
        ];
        for (_, person, other) in hear.into_iter().filter(|(hears, ..)| *hears) {
            let message = changed.message.as_ref();
            self.tell_chat(seal, person, other, message).await?;
        }
        Ok(Told::Done)
    }

    async fn tell_chat(
        &self,
        seal: &Arc<Seal>,
        person: &str,
        other: &str,
        message: Option<&Message>,
    ) -> Result<()> {
        let Some(chat) = self.chat_with(seal, person, other).await? else {
            return Ok(());
        };
        if let Some(message) = message {
            let hears = FromAstral::Message {
                friend: other.to_string(),
                message: as_told_to(person, message.clone()),
            };
            self.news.send_to(person, &hears);
        }
        self.news.send_to(person, &FromAstral::Chat { chat });
        Ok(())
    }

    /// A call is over, and stands in their chat.
    pub(crate) async fn tell_line(&self, line: Line) -> Result<()> {
        let Some(seal) = &self.messages.seal else {
            return Ok(());
        };
        let _turn = self.messages.telling.lock().await;
        let Line { by, to, message } = line;
        self.tell_chat(seal, &by, &to, Some(&message)).await?;
        self.tell_chat(seal, &to, &by, Some(&message)).await
    }

    /// What these two have changed on disk, not here: a message, or only how far one read.
    pub(crate) async fn tell_of(&self, one: &str, other: &str, at: Option<u64>) -> Result<()> {
        let Some(seal) = &self.messages.seal else {
            return Ok(());
        };
        let _turn = self.messages.telling.lock().await;
        let message = match at {
            Some(at) => {
                let both = (one.to_string(), other.to_string());
                self.store.message(seal.clone(), both, at).await?
            }
            None => None,
        };
        self.tell_chat(seal, one, other, message.as_ref()).await?;
        self.tell_chat(seal, other, one, message.as_ref()).await
    }

    async fn chat_with(&self, seal: &Arc<Seal>, person: &str, other: &str) -> Result<Option<Chat>> {
        if !self.news.watched(person) {
            return Ok(None);
        }
        let other = Some(other.to_string());
        let chats = self.store.chats(seal.clone(), person.to_string(), other);
        Ok(chats.await?.pop())
    }

    async fn looks(&self, me: String, what: LookUp) -> Result<Told> {
        let Some(seal) = self.messages.seal.clone() else {
            return Ok(no(NOT_NOW));
        };
        let _turn = self.messages.looking.acquire().await?;
        let page = match what {
            LookUp::Page { friend, near, many } => {
                let many = many.clamp(1, LONGEST_PAGE);
                self.store.page(seal, me, friend, near, many).await?
            }
            LookUp::Pins { friend } => self.store.pins(seal, me, friend).await?,
            LookUp::Search {
                words,
                friend,
                before,
            } => {
                let matches = self.store.search(seal, me, friend, &words, before).await?;
                return Ok(Told::Matches { matches });
            }
        };
        Ok(page.map_or_else(|| no(NO_CHAT), Told::Page))
    }

    /// Every chat of theirs, for everything they have open.
    pub(crate) async fn tell_chats(&self, person: &str) -> Result<()> {
        let _turn = self.messages.telling.lock().await;
        self.send_chats(person, None).await
    }

    /// The same for someone who starts watching. Nothing about a chat comes before it.
    pub(crate) async fn watch(
        &self,
        person: &str,
        device: &str,
        out: &Arc<Out>,
        by: By,
    ) -> Result<()> {
        let _turn = self.messages.telling.lock().await;
        self.news.watch(person, device, out.clone(), by);
        self.send_chats(person, Some(out)).await
    }

    async fn send_chats(&self, person: &str, only: Option<&Out>) -> Result<()> {
        if !self.news.watched(person) {
            return Ok(());
        }
        let you = person.to_string();
        let chats = match &self.messages.seal {
            Some(seal) => self.store.chats(seal.clone(), you.clone(), None).await?,
            None => Vec::new(),
        };
        let chats = FromAstral::Chats { you, chats };
        match only {
            Some(out) => out.sure(text(&chats)),
            None => self.news.send_to(person, &chats),
        }
        Ok(())
    }

    /// They aren't hidden any more, so friends see how far they have read.
    pub(crate) async fn tell_seen(&self, me: &str) -> Result<()> {
        let Some(seal) = &self.messages.seal else {
            return Ok(());
        };
        let friends = self.store.friend_ids(me.to_string()).await?;
        let _turn = self.messages.telling.lock().await;
        for friend in friends {
            if let Some(chat) = self.chat_with(seal, &friend, me).await? {
                self.news.send_to(&friend, &FromAstral::Chat { chat });
            }
        }
        Ok(())
    }
}

fn no(why: &str) -> Told {
    let why = why.to_string();
    Told::No { why }
}
