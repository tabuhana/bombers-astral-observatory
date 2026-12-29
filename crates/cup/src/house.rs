//! Where Communion lives inside another program. The door is open the whole time, so
//! that `cup` typed next to it finds it, also to turn it on.

use std::fs::File;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::Result;
use interprocess::local_socket::tokio::Listener;
use tokio::sync::watch;
use tokio::task::{AbortHandle, spawn_blocking};
use tokio::time::sleep;

use crate::local::{self, Answer, Ask, Caller};
use crate::stay::Began;
use crate::staying::Staying;
use crate::{Home, Keys};

const AGAIN: Duration = Duration::from_secs(1);

pub struct House {
    home: Home,
    keys: Arc<dyn Keys>,
    /// None while it's off.
    pub(crate) on: watch::Sender<Option<Arc<Staying>>>,
    /// Held while it goes on or off, so that only one of them happens.
    turning: tokio::sync::Mutex<()>,
    works: Mutex<Vec<AbortHandle>>,
    _lock: File,
}

impl House {
    /// None when another program has this folder.
    pub(crate) fn open(home: Home, keys: Arc<dyn Keys>) -> Result<Option<Arc<Self>>> {
        let Some(lock) = home.claim()? else {
            return Ok(None);
        };
        let door = local::open(&home)?;
        let house = Arc::new(Self {
            home,
            keys,
            on: watch::Sender::new(None),
            turning: tokio::sync::Mutex::default(),
            works: Mutex::default(),
            _lock: lock,
        });
        let answers = tokio::spawn(house.clone().answers(door));
        house.works().push(answers.abort_handle());
        Ok(Some(house))
    }

    /// With the key this computer has.
    pub(crate) async fn begin(self: &Arc<Self>) -> Began {
        let _turn = self.turning.lock().await;
        if self.on.borrow().is_some() {
            return Began::Already;
        }
        match self.try_to_begin().await {
            Ok(Some(name)) => Began::On { name },
            Ok(None) => Began::Refused,
            Err(error) => Began::not(&error),
        }
    }

    async fn try_to_begin(self: &Arc<Self>) -> Result<Option<String>> {
        let keys = self.keys.clone();
        let Some(key) = spawn_blocking(move || keys.load()).await?? else {
            return Ok(None);
        };
        let Some((staying, line)) = Staying::begin(&self.home, &key, None).await? else {
            return Ok(None);
        };
        let staying = Arc::new(staying);
        self.on.send_replace(Some(staying.clone()));

        let house = self.clone();
        let runs = staying.clone();
        let work = tokio::spawn(async move {
            let over = runs.over.notified();
            runs.run(&house.home, &key, line, over).await;
        });
        let mut works = self.works();
        works.retain(|work| !work.is_finished());
        works.push(work.abort_handle());
        drop(works);

        // Also when something in there broke.
        let house = self.clone();
        let name = staying.name.clone();
        tokio::spawn(async move {
            let _ = work.await;
            staying.is_gone();
            house.on.send_replace(None);
        });
        Ok(Some(name))
    }

    /// False when it was off already.
    pub(crate) async fn off(&self) -> bool {
        let _turn = self.turning.lock().await;
        let Some(staying) = self.on.borrow().clone() else {
            return false;
        };
        staying.over.notify_one();
        let _ = self.on.subscribe().wait_for(Option::is_none).await;
        true
    }

    /// None while it's off.
    pub(crate) async fn answer(self: &Arc<Self>, ask: Ask) -> Option<Answer> {
        match ask {
            Ask::On => Some(Answer::Began(self.begin().await)),
            Ask::Off => self.off().await.then_some(Answer::Off),
            ask => {
                let staying = self.on.borrow().clone()?;
                Some(staying.answer(ask).await)
            }
        }
    }

    async fn answers(self: Arc<Self>, door: Listener) {
        loop {
            match local::next(&door).await {
                Ok(caller) => drop(tokio::spawn(self.clone().serves(caller))),
                Err(_) => sleep(AGAIN).await,
            }
        }
    }

    /// Closing without a word says that it's off.
    async fn serves(self: Arc<Self>, caller: Caller) {
        if matches!(caller.ask, Ask::On | Ask::Off) {
            if let Some(answer) = self.answer(caller.ask).await {
                let _ = local::say(&caller.talk, &answer).await;
            }
            return;
        }
        let staying = self.on.borrow().clone();
        drop(self);
        if let Some(staying) = staying {
            local::serve(caller, &staying).await;
        }
    }

    pub(crate) fn close(&self) {
        // What ends below can't tell those who still listen any more.
        if let Some(staying) = self.on.send_replace(None) {
            staying.is_gone();
        }
        for work in self.works().drain(..) {
            work.abort();
        }
    }

    fn works(&self) -> std::sync::MutexGuard<'_, Vec<AbortHandle>> {
        self.works.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
