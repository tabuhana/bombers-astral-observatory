//! Communion inside another program, which calls it directly.

use std::sync::Arc;

use anyhow::{Result, bail};
use shared::{Call, CallHeard, Heard, News, Play};

use crate::get::library_keys;
use crate::house::House;
use crate::near::Near;
use crate::on::{Guest, On};
use crate::{Answer, Ask, Cup, Get, Home, Keys, Stays, SystemKeys, Told, get, here};

/// One for the whole program. It needs a tokio runtime that lives as long. Dropping it
/// lets go at once; `off` says goodbye first.
pub struct Communion {
    cup: Cup,
    house: Arc<House>,
}

/// Shows someone their friends.
pub type Watching = Near<(), News, ()>;
/// Plays with others.
pub type Playing = Near<Play, Heard, String>;
/// Calls friends. Dropping it leaves the call.
pub type Calling = Near<Call, CallHeard, ()>;

impl Communion {
    /// Off at first. None when another program has this folder.
    pub fn open(home: Home) -> Result<Option<Self>> {
        let keys = Arc::new(SystemKeys::new(&home.astral));
        Self::with(home, keys, Box::new(|page| drop(open::that_detached(page))))
    }

    /// With another place for the key, and another way to show the page to sign in on.
    pub fn with(
        home: Home,
        keys: Arc<dyn Keys>,
        show: Box<dyn Fn(&str) + Send + Sync>,
    ) -> Result<Option<Self>> {
        let Some(house) = House::open(home.clone(), keys.clone())? else {
            return Ok(None);
        };
        let cup = Cup {
            home,
            keys,
            stays: Stays::Within(house.clone()),
            show,
            ask: Arc::new(|_| bail!("nobody types here")),
            here: Arc::new(here),
        };
        Ok(Some(Self { cup, house }))
    }

    /// Signs in first when that's needed, and only if `guest` is there for it. Why it
    /// isn't on is a `NotOn` in the error, when it's one of those. Dropping this while it
    /// waits gives up.
    pub async fn on(&self, guest: &impl Guest) -> Result<On> {
        self.cup.on_with(guest, None).await
    }

    /// Says goodbye first. The sign-in is kept. False when it was off already.
    pub async fn off(&self) -> bool {
        self.house.off().await
    }

    pub fn is_on(&self) -> bool {
        self.house.on.borrow().is_some()
    }

    /// Returns once it is on, or off. Whoever types `cup on` or `cup off` changes it too,
    /// and it goes off when the sign-in doesn't work any more.
    pub async fn until(&self, on: bool) {
        let mut is = self.house.on.subscribe();
        let _ = is.wait_for(|now| now.is_some() == on).await;
    }

    /// None while it's off.
    pub async fn ask(&self, ask: Ask) -> Option<Answer> {
        self.house.answer(ask).await
    }

    /// None while it's off, as with the next two.
    pub fn watch(&self) -> Option<Watching> {
        Some(Watching::open(self.house.on.borrow().clone()?))
    }

    pub fn play(&self) -> Option<Playing> {
        Some(Playing::open(self.house.on.borrow().clone()?))
    }

    pub fn calls(&self) -> Option<Calling> {
        Some(Calling::open(self.house.on.borrow().clone()?))
    }

    /// Something from the library, its seal checked. Works while it's off. False when it
    /// didn't work, and then the last it told was why.
    pub async fn get(&self, asked: &Get, tell: &(dyn Fn(Told) + Sync)) -> bool {
        get(&self.cup.home, &library_keys(), asked, tell).await
    }
}

impl Drop for Communion {
    fn drop(&mut self) {
        self.house.close();
    }
}
