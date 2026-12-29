//! Communion inside another program, which calls it directly.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use shared::{Call, CallHeard, Heard, News, Play};
use tokio::runtime::{Builder, Runtime};
use tokio::task::JoinSet;

use crate::get::library_keys;
use crate::house::House;
use crate::near::Near;
use crate::on::{Guest, On};
use crate::staying::Staying;
use crate::{Answer, Ask, Cup, Get, Home, Keys, Not, Reason, Stays, Told, get, here, keys_for};

/// One for the whole program. Everything it does is on threads of its own, so whoever
/// calls needs no runtime and is never held up. Dropping it lets go at once; `off` says
/// goodbye first.
pub struct Communion {
    cup: Arc<Cup>,
    house: Arc<House>,
    threads: Threads,
}

struct Threads(Option<Runtime>);

impl Threads {
    fn new() -> Result<Self> {
        let threads = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("communion")
            .enable_all()
            .build();
        Ok(Self(Some(threads.context("there are no threads left")?)))
    }

    fn runtime(&self) -> &Runtime {
        self.0.as_ref().expect("only dropping takes it")
    }

    /// Whoever stops waiting for it ends it. None when something in it broke.
    async fn does<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Option<T> {
        let mut works = JoinSet::new();
        works.spawn_on(work, self.runtime().handle());
        works.join_next().await?.ok()
    }
}

impl Drop for Threads {
    fn drop(&mut self) {
        // Waiting for them isn't allowed where others wait for tasks.
        if let Some(threads) = self.0.take() {
            threads.shutdown_background();
        }
    }
}

const BROKE: &str = "Something in Communion broke";

/// Shows someone their friends.
pub type Watching = Near<(), News, ()>;
/// Plays with others.
pub type Playing = Near<Play, Heard, String>;
/// Calls friends. Dropping it leaves the call.
pub type Calling = Near<Call, CallHeard, ()>;

impl Communion {
    /// Off at first. None when another program has this folder.
    pub fn open(home: Home) -> Result<Option<Self>> {
        let keys = keys_for(&home);
        Self::with(home, keys, Box::new(|page| drop(open::that_detached(page))))
    }

    /// With another place for the key, and another way to show the page to sign in on.
    pub fn with(
        home: Home,
        keys: Arc<dyn Keys>,
        show: Box<dyn Fn(&str) + Send + Sync>,
    ) -> Result<Option<Self>> {
        let threads = Threads::new()?;
        let _in = threads.runtime().enter();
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
        drop(_in);
        let cup = Arc::new(cup);
        Ok(Some(Self {
            cup,
            house,
            threads,
        }))
    }

    /// Signs in first when that's needed, and only if `guest` is there for it. Why it
    /// isn't on is a `NotOn` in the error, when it's one of those. Dropping this while it
    /// waits gives up.
    pub async fn on(&self, guest: impl Guest + 'static) -> Result<On> {
        let cup = self.cup.clone();
        let on = async move { cup.on_with(&guest, None).await };
        self.threads.does(on).await.context(BROKE)?
    }

    /// Says goodbye first. The sign-in is kept. False when it was off already.
    pub async fn off(&self) -> bool {
        let house = self.house.clone();
        let off = async move { house.off().await };
        self.threads.does(off).await.unwrap_or(false)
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
        let house = self.house.clone();
        self.threads
            .does(async move { house.answer(ask).await })
            .await?
    }

    /// None while it's off, as with the next two.
    pub fn watch(&self) -> Option<Watching> {
        self.opens(Watching::open)
    }

    pub fn play(&self) -> Option<Playing> {
        self.opens(Playing::open)
    }

    pub fn calls(&self) -> Option<Calling> {
        self.opens(Calling::open)
    }

    /// Something from the library, its seal checked. Works while it's off. False when it
    /// didn't work, and then the last it told was why.
    pub async fn get(&self, asked: Get, tell: impl Fn(Told) + Send + Sync + 'static) -> bool {
        let (cup, tell) = (self.cup.clone(), Arc::new(tell));
        let tells = tell.clone();
        let fetch = async move { get(&cup.home, &library_keys(), &asked, &*tells).await };
        if let Some(went) = self.threads.does(fetch).await {
            return went;
        }
        tell(Told::Not(Not {
            why: Reason::Broken,
            text: BROKE.to_string(),
        }));
        false
    }

    fn opens<T>(&self, open: impl FnOnce(Arc<Staying>) -> T) -> Option<T> {
        let staying = self.house.on.borrow().clone()?;
        let _in = self.threads.runtime().enter();
        Some(open(staying))
    }
}

impl Drop for Communion {
    fn drop(&mut self) {
        self.house.close();
    }
}
