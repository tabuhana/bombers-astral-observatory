//! The programs on this computer that show someone their friends and chats, and what
//! they ask of a chat.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use shared::{
    Chat, DirectWith, Do, Friends, FromAstral, LARGEST_FILE, LookUp, Near, News, Outbox, Themes,
    ToAstral, Told, Unsent, Uploaded, With, safe_name,
};
use tokio::fs;
use tokio::sync::{Notify, oneshot, watch};
use tokio::time::{sleep, timeout};

use crate::astral::Astral;
use crate::pictures::good_file;
use crate::recent::{KEPT, Recent};
use crate::talks::ToSend;
use crate::unsent::ToWrite;

const WAIT: Duration = Duration::from_secs(12);
const UPLOAD_AGAIN: Duration = Duration::from_secs(5);
const AWAY: &str = "Astral can't be reached.";

/// What waits for one of them.
pub type ToShow = Outbox<()>;

pub struct Screens {
    now: Mutex<Now>,
    /// Whether it's known whose chats these are.
    known: watch::Sender<bool>,
    /// Something is unsent or can go, so there may be a file to upload.
    more: Arc<Notify>,
}

struct Now {
    last: u32,
    /// None while Astral can't be reached.
    line: Option<Arc<ToSend>>,
    /// These four are None until Astral says them, and stay when it's gone.
    friends: Option<Friends>,
    chats: Option<Chats>,
    themes: Option<Themes>,
    /// How many quick notes can be fetched.
    notes: Option<u32>,
    /// Whether they are from this line.
    friends_new: bool,
    chats_new: bool,
    themes_new: bool,
    notes_new: bool,
    recent: Recent,
    direct: Vec<DirectWith>,
    unsent: ToWrite,
    /// What Astral calls the files of those that it has, by their mark.
    uploaded: HashMap<String, String>,
    more: Arc<Notify>,
    /// What was asked of Astral and isn't answered.
    asked: HashMap<u32, Asked>,
    screens: HashMap<u32, Arc<ToShow>>,
}

struct Chats {
    you: String,
    all: Vec<Chat>,
}

enum Asked {
    ByScreen(oneshot::Sender<Told>),
    /// The one that is being sent, by its mark. There is never a second.
    Unsent(String),
    /// The newest of a friend's chat.
    Recent(String),
}

impl Screens {
    pub fn new(folder: &Path) -> Self {
        let more = Arc::new(Notify::new());
        let now = Mutex::new(Now {
            last: 0,
            line: None,
            friends: None,
            chats: None,
            themes: None,
            notes: None,
            friends_new: false,
            chats_new: false,
            themes_new: false,
            notes_new: false,
            recent: Recent::default(),
            direct: Vec::new(),
            unsent: ToWrite::read(folder),
            uploaded: HashMap::new(),
            more: more.clone(),
            asked: HashMap::new(),
            screens: HashMap::new(),
        });
        let known = watch::Sender::new(false);
        Self { now, known, more }
    }

    pub fn open(&self) -> (u32, Arc<ToShow>) {
        let mut now = self.now();
        let number = now.number();
        let shows = Arc::new(ToShow::default());
        let connected = now.line.is_some();
        tell(&shows, &News::Line { connected });
        // One from before the line dropped is old, and a new one is on its way.
        if let Some(friends) = &now.friends
            && (now.friends_new || !connected)
        {
            tell(&shows, &News::Friends(friends.clone()));
        }
        if let Some(chats) = &now.chats
            && (now.chats_new || !connected)
        {
            tell(&shows, &chats.news());
            tell(&shows, &now.waiting());
        }
        if let Some(themes) = &now.themes
            && (now.themes_new || !connected)
        {
            tell(&shows, &News::Themes(themes.clone()));
        }
        if let Some(waiting) = now.notes
            && (now.notes_new || !connected)
        {
            tell(&shows, &News::Notes { waiting });
        }
        let with = now.direct.clone();
        tell(&shows, &News::Direct { with });
        now.screens.insert(number, shows.clone());
        (number, shows)
    }

    pub fn close(&self, number: u32) {
        self.now().screens.remove(&number);
    }

    pub fn connected(&self, line: Arc<ToSend>) {
        let mut now = self.now();
        now.friends_new = false;
        now.chats_new = false;
        now.themes_new = false;
        now.notes_new = false;
        now.tell(&News::Line { connected: true });
        send(&line, &ToAstral::Friends);
        now.line = Some(line);
    }

    pub fn disconnected(&self) {
        let mut now = self.now();
        now.line = None;
        // Whoever waits for one of these hears that it's gone.
        now.asked.clear();
        // They don't wait there for long.
        now.uploaded.clear();
        now.tell(&News::Line { connected: false });
    }

    pub fn direct(&self, with: Vec<DirectWith>) {
        let mut now = self.now();
        if now.direct != with {
            now.direct = with.clone();
            now.tell(&News::Direct { with });
        }
    }

    pub fn heard(&self, said: FromAstral) {
        let mut now = self.now();
        match said {
            FromAstral::Friends(friends) => {
                now.tell(&News::Friends(friends.clone()));
                now.friends = Some(friends);
                now.friends_new = true;
            }
            FromAstral::Profile { of } => now.tell(&News::Profile { of }),
            FromAstral::Chats { you, chats } => {
                now.chats(Chats { you, all: chats });
                self.known.send_replace(now.chats.is_some());
            }
            FromAstral::Message { friend, message } => {
                now.recent.heard(&friend, message.clone());
                now.tell(&News::Message { friend, message });
            }
            FromAstral::Chat { chat } => {
                now.tell(&News::Chat { chat: chat.clone() });
                if let Some(chats) = &mut now.chats {
                    chats.all.retain(|one| one.friend != chat.friend);
                    chats.all.push(chat);
                }
            }
            FromAstral::Writing { friend } => now.tell(&News::Writing { friend }),
            FromAstral::Phone {
                asking,
                device,
                until,
            } => now.tell(&News::Phone {
                asking,
                device,
                until,
            }),
            FromAstral::Devices { new } => now.tell(&News::Devices { new }),
            FromAstral::Themes(themes) => {
                now.tell(&News::Themes(themes.clone()));
                now.themes = Some(themes);
                now.themes_new = true;
            }
            FromAstral::Quick { waiting } => {
                now.tell(&News::Notes { waiting });
                now.notes = Some(waiting);
                now.notes_new = true;
            }
            FromAstral::Told { ask, told } => now.told(ask, told),
            // The rest is for programs that play.
            _ => {}
        }
    }

    pub async fn does(&self, what: Do) -> Told {
        match what {
            Do::Write {
                friend,
                mark,
                words,
                reply,
                file,
                with: _,
            } => {
                // Right after `cup on` it takes Astral a moment to say.
                let mut known = self.known.subscribe();
                if !matches!(timeout(WAIT, known.wait_for(|is| *is)).await, Ok(Ok(_))) {
                    return trouble(AWAY);
                }
                let name = file.as_ref().and_then(|file| file.file_name());
                let name = name.map(|name| safe_name(&name.to_string_lossy()));
                let file = match file {
                    Some(file) => match self.copy(&mark, &file).await {
                        Ok(copy) => Some(copy),
                        Err(error) => return trouble(&format!("{error:#}")),
                    },
                    None => None,
                };
                self.now().write(Unsent {
                    mark,
                    friend,
                    words,
                    reply,
                    file,
                    name,
                    why: None,
                })
            }
            Do::Again { mark } => {
                let mut now = self.now();
                let kept = now.unsent.stays(&mark, None);
                now.unsent_changed(kept)
            }
            Do::Forget { mark } => {
                let mut now = self.now();
                if now.sending() == Some(&mark) {
                    return trouble("It's being sent right now.");
                }
                let kept = now.unsent.forget(&mark);
                now.unsent_changed(kept)
            }
            what => self.ask(|ask| ToAstral::Do { ask, what }).await,
        }
    }

    async fn copy(&self, mark: &str, file: &Path) -> Result<PathBuf> {
        good_file(file, LARGEST_FILE)?;
        let place = self.now().unsent.place(mark);
        if let Some(folder) = place.parent() {
            fs::create_dir_all(folder).await?;
        }
        fs::copy(file, &place).await?;
        Ok(place)
    }

    /// Gives Astral the files of what isn't sent yet, for as long as `cup` is on.
    pub async fn upload(&self, astral: &Astral) {
        loop {
            let next = self.now().to_upload();
            let Some((mark, file, name)) = next else {
                self.more.notified().await;
                continue;
            };
            match astral.upload(&file, &name).await {
                Ok(told) => self.now().uploaded(mark, told),
                Err(_) => sleep(UPLOAD_AGAIN).await,
            }
        }
    }

    pub async fn look_up(&self, what: LookUp) -> Told {
        if let LookUp::Page {
            friend,
            near: Near::Newest,
            many,
        } = &what
        {
            let now = self.now();
            if now.line.is_none()
                && let Some(page) = now.recent.newest(friend, *many)
            {
                return Told::Page(page);
            }
        }
        self.ask(|ask| ToAstral::LookUp { ask, what }).await
    }

    async fn ask(&self, what: impl FnOnce(u32) -> ToAstral) -> Told {
        let (answers, answer) = oneshot::channel();
        let ask = {
            let mut now = self.now();
            let Some(line) = now.line.clone() else {
                return trouble(AWAY);
            };
            let ask = now.number();
            now.asked.insert(ask, Asked::ByScreen(answers));
            send(&line, &what(ask));
            ask
        };
        match timeout(WAIT, answer).await {
            Ok(Ok(told)) => told,
            _ => {
                self.now().asked.remove(&ask);
                trouble(AWAY)
            }
        }
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Now {
    fn number(&mut self) -> u32 {
        self.last += 1;
        self.last
    }

    fn chats(&mut self, chats: Chats) {
        // What isn't sent of someone else who used this computer is never sent.
        if self.unsent.belongs_to(&chats.you).is_err() {
            return;
        }
        self.tell(&chats.news());
        if !self.chats_new {
            self.tell(&self.waiting());
        }
        for friend in self.recent.only(&chats.all) {
            let look = LookUp::Page {
                friend: friend.clone(),
                near: Near::Newest,
                many: KEPT,
            };
            let ask = self.number();
            self.asked.insert(ask, Asked::Recent(friend));
            if let Some(line) = &self.line {
                send(line, &ToAstral::LookUp { ask, what: look });
            }
        }
        self.chats = Some(chats);
        self.chats_new = true;
        self.send_next();
    }

    fn told(&mut self, ask: u32, told: Told) {
        match self.asked.remove(&ask) {
            Some(Asked::ByScreen(answers)) => {
                // It may have given up already.
                let _ = answers.send(told);
            }
            Some(Asked::Recent(friend)) => {
                if let Told::Page(page) = told {
                    self.recent.page(&friend, page);
                }
            }
            Some(Asked::Unsent(mark)) => {
                self.uploaded.remove(&mark);
                let kept = match told {
                    Told::No { why } | Told::Trouble { why } => self.unsent.stays(&mark, Some(why)),
                    _ => self.unsent.forget(&mark),
                };
                self.unsent_changed(kept);
            }
            None => {}
        }
    }

    fn write(&mut self, one: Unsent) -> Told {
        let mark = one.mark.clone();
        let kept = match self.unsent.add(one) {
            Ok(true) => Ok(()),
            Ok(false) => {
                let _ = self.unsent.forget(&mark);
                return trouble("Too much is waiting to be sent already.");
            }
            Err(error) => Err(error),
        };
        self.unsent_changed(kept)
    }

    fn unsent_changed(&mut self, kept: anyhow::Result<()>) -> Told {
        self.tell(&self.waiting());
        self.send_next();
        match kept {
            Ok(()) => Told::Done,
            Err(error) => trouble(&format!("It couldn't be kept on this computer: {error}")),
        }
    }

    fn sending(&self) -> Option<&String> {
        self.asked.values().find_map(|asked| match asked {
            Asked::Unsent(mark) => Some(mark),
            _ => None,
        })
    }

    fn to_upload(&self) -> Option<(String, PathBuf, String)> {
        if !self.chats_new || self.line.is_none() {
            return None;
        }
        let next = self.unsent.to_upload(&self.uploaded)?.clone();
        Some((next.mark, next.file?, next.name.unwrap_or_default()))
    }

    fn uploaded(&mut self, mark: String, told: Uploaded) {
        match told {
            // With the line gone in between, it may wait there for too long.
            Uploaded::Done { .. } if self.line.is_none() => {}
            Uploaded::Done { version } => {
                self.uploaded.insert(mark, version);
                self.send_next();
            }
            Uploaded::Wrong { why } => {
                let kept = self.unsent.stays(&mark, Some(why));
                self.unsent_changed(kept);
            }
        }
    }

    /// One at a time, so they arrive in the order they were written.
    fn send_next(&mut self) {
        self.more.notify_one();
        if !self.chats_new || self.sending().is_some() {
            return;
        }
        let (Some(line), Some(next)) =
            (self.line.clone(), self.unsent.next(&self.uploaded).cloned())
        else {
            return;
        };
        let ask = self.number();
        self.asked.insert(ask, Asked::Unsent(next.mark.clone()));
        let with = self.uploaded.get(&next.mark).map(|version| With {
            version: version.clone(),
            name: next.name.unwrap_or_default(),
        });
        let what = Do::Write {
            with,
            friend: next.friend,
            mark: next.mark,
            words: next.words,
            reply: next.reply,
            file: None,
        };
        send(&line, &ToAstral::Do { ask, what });
    }

    fn waiting(&self) -> News {
        let messages = self.unsent.all().to_vec();
        News::Waiting { messages }
    }

    fn tell(&self, news: &News) {
        for shows in self.screens.values() {
            tell(shows, news);
        }
    }
}

impl Chats {
    fn news(&self) -> News {
        let (you, chats) = (self.you.clone(), self.all.clone());
        News::Chats { you, chats }
    }
}

fn trouble(why: &str) -> Told {
    let why = why.to_string();
    Told::Trouble { why }
}

fn send(line: &ToSend, what: &ToAstral) {
    line.sure(serde_json::to_string(what).expect("only words and numbers"));
}

fn tell(shows: &ToShow, news: &News) {
    shows.sure(serde_json::to_string(news).expect("only words and numbers"));
}
