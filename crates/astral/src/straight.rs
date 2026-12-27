//! Tells two friends where the other's `cup` is, once both have joined, so that they can
//! talk without Astral. It's only in memory, and nothing of what they say comes by here.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use shared::{FromAstral, Spot, Straight};
use tokio::sync::Mutex;

use crate::app::Astral;
use crate::friends::are_friends;
use crate::room::{Out, text};
use crate::store::Store;

/// Who has joined, and with whom.
pub type Joined = Mutex<HashMap<(String, String), Side>>;

pub struct Side {
    out: Arc<Out>,
    spot: Spot,
}

impl Side {
    fn is_on(&self, out: &Arc<Out>) -> bool {
        Arc::ptr_eq(&self.out, out)
    }
}

impl Astral {
    /// Without a spot they leave.
    pub(crate) async fn straight(
        &self,
        me: &str,
        friend: String,
        spot: Option<Spot>,
        out: &Arc<Out>,
    ) -> Result<()> {
        match spot {
            Some(spot) => self.join(me, friend, spot, out).await,
            None => {
                self.close(me, out, &friend).await;
                Ok(())
            }
        }
    }

    async fn join(&self, me: &str, friend: String, spot: Spot, out: &Arc<Out>) -> Result<()> {
        // Held while asking, so nobody stays in who was removed meanwhile.
        let mut joined = self.joined.lock().await;
        let (one, other) = (me.to_string(), friend.clone());
        if !spot.makes_sense() || !self.store.friends_now(one, other).await? {
            say(out, &friend, Straight::No);
            return Ok(());
        }
        let mine = (me.to_string(), friend.clone());
        let side = Side {
            out: out.clone(),
            spot: spot.clone(),
        };
        let before = joined.insert(mine, side);
        if let Some(elsewhere) = before.as_ref().filter(|before| !before.is_on(out)) {
            say(&elsewhere.out, &friend, Straight::Elsewhere);
        }
        match joined.get(&(friend.clone(), me.to_string())) {
            Some(theirs) => {
                say(out, &friend, Straight::Meet(theirs.spot.clone()));
                say(&theirs.out, me, Straight::Meet(spot));
            }
            None if before.is_none() => self.news.send_to(&friend, &about(me, Straight::There)),
            None => {}
        }
        Ok(())
    }

    async fn close(&self, me: &str, out: &Arc<Out>, friend: &str) {
        let mut joined = self.joined.lock().await;
        let mine = (me.to_string(), friend.to_string());
        if joined.get(&mine).is_some_and(|side| side.is_on(out)) {
            joined.remove(&mine);
            if let Some(theirs) = joined.get(&(mine.1, mine.0)) {
                say(&theirs.out, me, Straight::Left);
            }
            self.tell_gone(&joined, me, friend);
        }
    }

    /// The line is gone, and with it everywhere it joined.
    pub(crate) async fn leave(&self, me: &str, out: &Arc<Out>) {
        let mut joined = self.joined.lock().await;
        let left: Vec<String> = joined
            .extract_if(|(one, _), side| one == me && side.is_on(out))
            .map(|((_, other), _)| other)
            .collect();
        for friend in left {
            self.tell_gone(&joined, me, &friend);
        }
    }

    /// They aren't friends any more.
    pub(crate) async fn part(&self, one: &str, other: &str) {
        let mut joined = self.joined.lock().await;
        let both = [(one, other), (other, one)];
        let sides = both.map(|(one, other)| joined.remove(&(one.to_string(), other.to_string())));
        let only_one = sides.iter().flatten().count() == 1;
        for ((one, other), side) in both.into_iter().zip(sides) {
            if let Some(side) = side {
                say(&side.out, other, Straight::No);
                if only_one {
                    self.tell_gone(&joined, one, other);
                }
            }
        }
    }

    /// Someone starts watching, and hears who waits for them.
    pub(crate) async fn show_waiting(&self, me: &str, out: &Arc<Out>) {
        let joined = self.joined.lock().await;
        for (one, _) in joined.keys().filter(|(_, other)| other == me) {
            say(out, one, Straight::There);
        }
    }

    fn tell_gone(&self, joined: &HashMap<(String, String), Side>, me: &str, friend: &str) {
        self.news.send_to(friend, &about(me, Straight::Gone));
        let theirs = joined.get(&(friend.to_string(), me.to_string()));
        if let Some(theirs) = theirs.filter(|side| !self.news.hears(friend, &side.out)) {
            say(&theirs.out, me, Straight::Gone);
        }
    }
}

impl Store {
    async fn friends_now(&self, one: String, other: String) -> Result<bool> {
        self.with(move |db| are_friends(db, &one, &other)).await
    }
}

fn about(friend: &str, now: Straight) -> FromAstral {
    let friend = friend.to_string();
    FromAstral::Straight { friend, now }
}

fn say(out: &Out, friend: &str, now: Straight) {
    out.sure(text(&about(friend, now)));
}
