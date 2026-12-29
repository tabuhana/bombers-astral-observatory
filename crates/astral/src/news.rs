//! Tells everyone who watches their friends what changed, by itself.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use shared::{Friends, FromAstral, Themes};
use tokio::sync::Notify;
use tokio::time::sleep;

use crate::app::Astral;
use crate::friends::friends_of;
use crate::profile::Pages;
use crate::room::{Out, text};

const AFTER_TROUBLE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct News {
    watching: Mutex<HashMap<String, Vec<Watcher>>>,
    changed: Mutex<Changed>,
    wake: Notify,
}

struct Watcher {
    out: Arc<Out>,
    /// The id of the computer it's on.
    device: String,
    /// The last list it was sent. The same one again would only say that something
    /// happened that it can't see.
    heard: Option<Friends>,
    /// What every page looked like then.
    pages: Option<Pages>,
    own: Option<Own>,
    by: By,
}

/// What a line is held open by.
#[derive(Clone, Copy, PartialEq)]
pub enum By {
    Cup,
    /// It hears of friends and messages, and nothing else.
    Page,
}

impl Watcher {
    fn tell(&self, what: &FromAstral) {
        let for_pages = matches!(
            what,
            FromAstral::Friends(_)
                | FromAstral::Profile { .. }
                | FromAstral::Chats { .. }
                | FromAstral::Chat { .. }
                | FromAstral::Message { .. }
                | FromAstral::Writing { .. }
        );
        if self.by == By::Cup || for_pages {
            self.out.sure(text(what));
        }
    }
}

/// What only they themselves see.
#[derive(Clone, PartialEq)]
struct Own {
    themes: Themes,
    /// How many quick notes can be fetched.
    waiting: u32,
}

/// Whose lists may be different now.
#[derive(Default)]
struct Changed {
    people: BTreeSet<String>,
    friends_of: BTreeSet<String>,
    own: BTreeSet<String>,
}

impl News {
    pub fn watch(&self, person: &str, device: &str, out: Arc<Out>, by: By) {
        let watcher = Watcher {
            out,
            device: device.to_string(),
            heard: None,
            pages: None,
            own: None,
            by,
        };
        let mut watching = lock(&self.watching);
        watching
            .entry(person.to_string())
            .or_default()
            .push(watcher);
        drop(watching);
        self.tell(&[person]);
        self.own(person);
    }

    pub fn forget(&self, person: &str, out: &Arc<Out>) {
        let mut watching = lock(&self.watching);
        if let Some(watchers) = watching.get_mut(person) {
            watchers.retain(|one| !Arc::ptr_eq(&one.out, out));
            if watchers.is_empty() {
                watching.remove(person);
            }
        }
    }

    /// Something in their own lists changed.
    pub fn tell(&self, people: &[&str]) {
        let people = people.iter().map(|person| person.to_string());
        lock(&self.changed).people.extend(people);
        self.wake.notify_one();
    }

    /// Something their friends see of them changed. Their other computers show it too.
    pub fn about(&self, person: &str) {
        lock(&self.changed).friends_of.insert(person.to_string());
        self.tell(&[person]);
    }

    /// Their themes or quick notes changed.
    pub fn own(&self, person: &str) {
        lock(&self.changed).own.insert(person.to_string());
        self.wake.notify_one();
    }

    async fn next(&self) -> Changed {
        loop {
            let changed = std::mem::take(&mut *lock(&self.changed));
            let Changed {
                people,
                friends_of,
                own,
            } = &changed;
            if !(people.is_empty() && friends_of.is_empty() && own.is_empty()) {
                return changed;
            }
            self.wake.notified().await;
        }
    }

    pub fn watched(&self, person: &str) -> bool {
        lock(&self.watching).contains_key(person)
    }

    pub fn hears(&self, person: &str, out: &Arc<Out>) -> bool {
        let watching = lock(&self.watching);
        let mut theirs = watching.get(person).into_iter().flatten();
        theirs.any(|one| Arc::ptr_eq(&one.out, out))
    }

    /// To everything they have open.
    pub fn send_to(&self, person: &str, what: &FromAstral) {
        for one in lock(&self.watching).get(person).into_iter().flatten() {
            one.tell(what);
        }
    }

    /// To one computer of theirs, if it's there.
    pub fn send_to_device(&self, person: &str, device: &str, what: &FromAstral) {
        let watching = lock(&self.watching);
        let theirs = watching.get(person).into_iter().flatten();
        for one in theirs.filter(|one| one.device == device) {
            one.tell(what);
        }
    }

    fn send_own(&self, person: &str, own: &Own) {
        let mut watching = lock(&self.watching);
        for one in watching.get_mut(person).into_iter().flatten() {
            let was = one.own.replace(own.clone());
            if was.as_ref().map(|was| &was.themes) != Some(&own.themes) {
                one.tell(&FromAstral::Themes(own.themes.clone()));
            }
            if was.map(|was| was.waiting) != Some(own.waiting) {
                let waiting = own.waiting;
                one.tell(&FromAstral::Quick { waiting });
            }
        }
    }

    fn send(&self, person: &str, friends: &Friends, pages: &Pages) {
        let mut watching = lock(&self.watching);
        for one in watching.get_mut(person).into_iter().flatten() {
            if one.heard.as_ref() != Some(friends) {
                one.tell(&FromAstral::Friends(friends.clone()));
                one.heard = Some(friends.clone());
            }
            let was = one.pages.replace(pages.clone()).unwrap_or_default();
            for (of, page) in pages {
                // A new friend's comes with the list.
                if was.get(of).is_some_and(|was| was != page) {
                    let of = of.clone();
                    one.tell(&FromAstral::Profile { of });
                }
            }
        }
    }
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Only this sends lists, one after another, so an older one never comes last.
pub async fn keep_news(astral: Arc<Astral>) {
    loop {
        let changed = astral.news.next().await;
        let mut people = changed.people;
        for person in changed.friends_of {
            match astral.store.friend_ids(person.clone()).await {
                Ok(friends) => people.extend(friends),
                Err(error) => {
                    trouble(&error).await;
                    astral.news.about(&person);
                }
            }
        }
        for person in people {
            if !astral.news.watched(&person) {
                continue;
            }
            match seen_by(&astral, &person).await {
                Ok((friends, pages)) => astral.news.send(&person, &friends, &pages),
                Err(error) => {
                    trouble(&error).await;
                    astral.news.tell(&[&person]);
                }
            }
        }
        // Without the key nothing of theirs can be read or taken.
        let watched = |person: &String| astral.news.watched(person);
        let own = changed.own.into_iter().filter(watched);
        for person in own.filter(|_| astral.messages.seal().is_some()) {
            match own_of(&astral, &person).await {
                Ok(own) => astral.news.send_own(&person, &own),
                Err(error) => {
                    trouble(&error).await;
                    astral.news.own(&person);
                }
            }
        }
    }
}

/// The pages come first. One that is asked for after the list is never older than what
/// is remembered here.
async fn seen_by(astral: &Astral, person: &str) -> Result<(Friends, Pages)> {
    let pages = astral.store.pages(person.to_string()).await?;
    Ok((friends_of(astral, person.to_string()).await?, pages))
}

async fn own_of(astral: &Astral, person: &str) -> Result<Own> {
    let person = person.to_string();
    Ok(Own {
        themes: astral.store.themes(person.clone()).await?,
        waiting: astral.store.notes_waiting(person).await?,
    })
}

async fn trouble(error: &anyhow::Error) {
    eprintln!("news: {error:#}");
    sleep(AFTER_TROUBLE).await;
}
