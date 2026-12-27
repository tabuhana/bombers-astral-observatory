//! Whom this computer passes files straight to and from, and how far each of them is.

mod kept;
mod meeting;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use shared::{Between, Direct, DirectWith, Passes, Passing, Spot, Straight, ToAstral, safe_name};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::timeout;

use crate::direct::kept::Kept;
use crate::screens::Screens;
use crate::straight::{Ended, Way};
use crate::talks::ToSend;

const AWAY: &str = "Astral can't be reached.";
const NO_FINDER: &str = "Astral can't bring two computers together yet.";
const NOT_WITH_THEM: &str = "You aren't connected with them for that.";
const TELLS_AGAIN: Duration = Duration::from_millis(250);
const MOST_OVER: usize = 20;
const LONGEST_MARK: usize = 64;
const GOODBYE: Duration = Duration::from_secs(1);

pub struct Directs {
    now: Mutex<Now>,
    screens: Arc<Screens>,
}

struct Now {
    line: Option<Arc<ToSend>>,
    /// What says where this computer is seen from.
    finder: Option<SocketAddr>,
    friends: HashSet<String>,
    /// Friends who wait for this one.
    there: BTreeSet<String>,
    with: BTreeMap<String, With>,
    kept: Kept,
    last: u32,
}

/// One friend, from joining to leaving.
struct With {
    number: u32,
    now: Between,
    folder: PathBuf,
    files: Vec<Passing>,
    /// To its meeting.
    says: UnboundedSender<Hears>,
    /// At every change of what waits or was stopped.
    changed: watch::Sender<()>,
    way: Option<Arc<Way>>,
    work: Option<AbortHandle>,
    told: Instant,
}

/// What a meeting hears from outside.
enum Hears {
    Meet(Spot),
    Left,
    Elsewhere,
    /// Astral is there again, and doesn't know of it.
    Line,
}

/// Which joining, because one that was left may still be busy when the next begins.
#[derive(Clone)]
struct Who {
    friend: String,
    number: u32,
}

impl Directs {
    pub fn new(folder: &Path, screens: Arc<Screens>) -> Self {
        let now = Mutex::new(Now {
            line: None,
            finder: None,
            friends: HashSet::new(),
            there: BTreeSet::new(),
            with: BTreeMap::new(),
            kept: Kept::read(folder),
            last: 0,
        });
        Self { now, screens }
    }

    pub fn connected(&self, line: Arc<ToSend>, finder: Option<SocketAddr>) {
        let mut now = self.now();
        now.line = Some(line);
        now.finder = finder;
        for with in now.with.values() {
            let _ = with.says.send(Hears::Line);
        }
    }

    pub fn disconnected(&self) {
        let mut now = self.now();
        now.line = None;
        now.there.clear();
        self.tell(&now);
    }

    pub fn belongs_to(&self, you: &str) {
        self.now().kept.belongs_to(you);
    }

    pub fn friends_are(&self, friends: HashSet<String>) {
        let mut now = self.now();
        // A new friend isn't in the list for a moment.
        let gone: Vec<String> = now.friends.difference(&friends).cloned().collect();
        for friend in &gone {
            now.leave(friend);
            now.kept.forget_friend(friend);
        }
        now.friends = friends;
        self.tell(&now);
    }

    pub fn heard(&self, friend: String, said: Straight) {
        let mut now = self.now();
        let says = match said {
            Straight::There => {
                now.there.insert(friend);
                return self.tell(&now);
            }
            Straight::Gone => {
                now.there.remove(&friend);
                return self.tell(&now);
            }
            Straight::No => {
                now.there.remove(&friend);
                now.leave(&friend);
                now.kept.forget_friend(&friend);
                return self.tell(&now);
            }
            Straight::Meet(spot) => Hears::Meet(spot),
            Straight::Left => Hears::Left,
            Straight::Elsewhere => Hears::Elsewhere,
        };
        if let Some(with) = now.with.get(&friend) {
            let _ = with.says.send(says);
        }
    }

    /// Why not, in words to show.
    pub fn does(self: &Arc<Self>, what: Direct) -> Result<Vec<DirectWith>, String> {
        let mut now = self.now();
        match what {
            Direct::Join { friend, folder } => self.join(&mut now, friend, folder)?,
            Direct::Leave { friend } => {
                now.leave(&friend);
                now.kept.forget_friend(&friend);
            }
            Direct::Send { friend, mark, file } => now.send(&friend, mark, file)?,
            Direct::Stop { friend, mark } => now.stop(&friend, &mark),
            Direct::List => return Ok(now.list()),
        }
        self.tell(&now);
        Ok(now.list())
    }

    fn join(
        self: &Arc<Self>,
        now: &mut Now,
        friend: String,
        folder: PathBuf,
    ) -> Result<(), String> {
        if !folder.is_dir() {
            return Err(format!("There's no folder {}", folder.display()));
        }
        if let Some(with) = now.with.get_mut(&friend)
            && with.now != Between::NoWay
        {
            with.folder = folder;
            return Ok(());
        }
        if now.line.is_none() {
            return Err(AWAY.to_string());
        }
        let Some(finder) = now.finder else {
            return Err(NO_FINDER.to_string());
        };

        now.last += 1;
        let who = Who {
            friend: friend.clone(),
            number: now.last,
        };
        let (says, hears) = unbounded_channel();
        let work = tokio::spawn(self.clone().meeting(who, finder, hears));
        let waits = now.kept.out(&friend);
        let files = waits.map(|one| waiting(&one.mark, &one.file)).collect();
        let with = With {
            number: now.last,
            now: Between::Waiting,
            folder,
            files,
            says,
            changed: watch::Sender::new(()),
            way: None,
            work: Some(work.abort_handle()),
            told: Instant::now(),
        };
        now.with.insert(friend, with);
        Ok(())
    }

    /// `cup` goes off. What isn't through goes on another time.
    pub async fn off(&self) {
        let ways: Vec<_> = {
            let mut now = self.now();
            let with = std::mem::take(&mut now.with).into_values();
            with.filter_map(|with| {
                if let Some(work) = with.work {
                    work.abort();
                }
                with.way
            })
            .collect()
        };
        let all = ways.iter().map(|way| way.close(Ended::Lost));
        let _ = timeout(GOODBYE, futures_util::future::join_all(all)).await;
    }

    fn tell(&self, now: &Now) {
        self.screens.direct(now.list());
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Now {
    fn list(&self) -> Vec<DirectWith> {
        let over = |with: &&With| with.now == Between::NoWay;
        let there = self.there.iter();
        let there = there.filter(|friend| self.with.get(*friend).as_ref().is_none_or(over));
        let there = there.map(|friend| DirectWith {
            friend: friend.clone(),
            now: Between::There,
            files: Vec::new(),
        });
        // Trying again is better than hearing that it didn't work.
        let with = self.with.iter();
        let with = with.filter(|(friend, with)| !(over(with) && self.there.contains(*friend)));
        let with = with.map(|(friend, with)| DirectWith {
            friend: friend.clone(),
            now: with.now,
            files: with.files.clone(),
        });
        there.chain(with).collect()
    }

    fn mine(&mut self, who: &Who) -> Option<&mut With> {
        let with = self.with.get_mut(&who.friend)?;
        (with.number == who.number).then_some(with)
    }

    fn leave(&mut self, friend: &str) {
        let Some(with) = self.with.remove(friend) else {
            return;
        };
        if let Some(way) = with.way {
            tokio::spawn(async move { way.close(Ended::Left).await });
        }
        if let Some(work) = with.work {
            work.abort();
        }
        self.say(friend, None);
    }

    /// To Astral. Without a spot it's over.
    fn say(&self, friend: &str, spot: Option<Spot>) {
        if let Some(line) = &self.line {
            let friend = friend.to_string();
            let said = ToAstral::Straight { friend, spot };
            line.sure(serde_json::to_string(&said).expect("only words and numbers"));
        }
    }

    fn send(&mut self, friend: &str, mark: String, file: PathBuf) -> Result<(), String> {
        let with = self.with.get_mut(friend);
        let Some(with) = with.filter(|with| with.now != Between::NoWay) else {
            return Err(NOT_WITH_THEM.to_string());
        };
        if with.files.iter().any(|one| one.mark == mark) {
            return Ok(());
        }
        if mark.len() > LONGEST_MARK {
            return Err("That mark is too long.".to_string());
        }
        // `cup` isn't in the folder that whoever typed it is in.
        if !file.is_absolute() || !file.is_file() {
            return Err(format!("There's no file at {}", file.display()));
        }
        with.files.push(waiting(&mark, &file));
        self.kept.sends(friend, &mark, file);
        with.changed.send_replace(());
        Ok(())
    }

    fn stop(&mut self, friend: &str, mark: &str) {
        if let Some(with) = self.with.get_mut(friend) {
            with.files.retain(|one| one.mark != mark);
            with.changed.send_replace(());
        }
        self.kept.forget(friend, mark);
    }
}

impl With {
    fn file(&mut self, mark: &str) -> Option<&mut Passing> {
        self.files.iter_mut().find(|one| one.mark == mark)
    }

    /// Those that are over don't pile up.
    fn tidy(&mut self) {
        let over = self.files.iter().filter(|one| one.now.is_over()).count();
        let mut too_many = over.saturating_sub(MOST_OVER);
        self.files.retain(|one| {
            let goes = too_many > 0 && one.now.is_over();
            too_many -= usize::from(goes);
            !goes
        });
    }
}

fn waiting(mark: &str, file: &Path) -> Passing {
    let name = file.file_name().unwrap_or_default();
    Passing {
        mark: mark.to_string(),
        name: safe_name(&name.to_string_lossy()),
        size: file.metadata().map_or(0, |file| file.len()),
        here: 0,
        out: true,
        now: Passes::Waits,
        why: None,
        place: None,
    }
}
