//! Tells everyone who watches their friends what changed, by itself.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use shared::{Friends, FromAstral};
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
    /// The last list it was sent. The same one again would only say that something
    /// happened that it can't see.
    heard: Option<Friends>,
    /// What every page looked like then.
    pages: Option<Pages>,
}

/// Whose lists may be different now.
#[derive(Default)]
struct Changed {
    people: BTreeSet<String>,
    friends_of: BTreeSet<String>,
}

impl News {
    pub fn watch(&self, person: &str, out: Arc<Out>) {
        let watcher = Watcher {
            out,
            heard: None,
            pages: None,
        };
        let mut watching = lock(&self.watching);
        watching
            .entry(person.to_string())
            .or_default()
            .push(watcher);
        drop(watching);
        self.tell(&[person]);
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

    async fn next(&self) -> Changed {
        loop {
            let changed = std::mem::take(&mut *lock(&self.changed));
            if !(changed.people.is_empty() && changed.friends_of.is_empty()) {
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
            one.out.sure(text(what));
        }
    }

    fn send(&self, person: &str, friends: &Friends, pages: &Pages) {
        let mut watching = lock(&self.watching);
        for one in watching.get_mut(person).into_iter().flatten() {
            if one.heard.as_ref() != Some(friends) {
                one.out.sure(text(&FromAstral::Friends(friends.clone())));
                one.heard = Some(friends.clone());
            }
            let was = one.pages.replace(pages.clone()).unwrap_or_default();
            for (of, page) in pages {
                // A new friend's comes with the list.
                if was.get(of).is_some_and(|was| was != page) {
                    let of = of.clone();
                    one.out.sure(text(&FromAstral::Profile { of }));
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
    }
}

/// The pages come first. One that is asked for after the list is never older than what
/// is remembered here.
async fn seen_by(astral: &Astral, person: &str) -> Result<(Friends, Pages)> {
    let pages = astral.store.pages(person.to_string()).await?;
    Ok((friends_of(astral, person.to_string()).await?, pages))
}

async fn trouble(error: &anyhow::Error) {
    eprintln!("news: {error:#}");
    sleep(AFTER_TROUBLE).await;
}
