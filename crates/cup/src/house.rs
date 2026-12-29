//! Where Communion lives inside another program. The door is open the whole time, so
//! that `cup` typed next to it finds it, also to turn it on.

use std::fs::File;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use interprocess::local_socket::tokio::Listener;
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinSet, spawn_blocking};
use tokio::time::{sleep, timeout};

use crate::local::{self, Answer, Ask, Caller};
use crate::stay::Began;
use crate::staying::Staying;
use crate::{Home, Keys};

const AGAIN: Duration = Duration::from_secs(1);
const LOOK: Duration = Duration::from_millis(10);
const LONGEST_END: Duration = Duration::from_secs(5);

pub struct House {
    home: Home,
    keys: Arc<dyn Keys>,
    /// None while it's off.
    pub(crate) on: watch::Sender<Option<Arc<Staying>>>,
    /// Held while it goes on or off, so that only one of them happens.
    turning: tokio::sync::Mutex<()>,
    /// None once it is closed.
    works: Mutex<Option<Vec<AbortHandle>>>,
    lock: Mutex<Option<File>>,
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
            works: Mutex::new(Some(Vec::new())),
            lock: Mutex::new(Some(lock)),
        });
        let answers = tokio::spawn(house.clone().answers(door));
        house.holds(answers.abort_handle());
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
        self.holds(work.abort_handle());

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
        // They end with this.
        let mut callers = JoinSet::new();
        loop {
            while callers.try_join_next().is_some() {}
            match local::next(&door).await {
                Ok(caller) => drop(callers.spawn(self.clone().serves(caller))),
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

    /// Lets go of everything, and of the folder last: whoever opens that next needs the
    /// door to be gone. It has to be waited for on the threads all of it is on.
    pub(crate) async fn ends(&self) {
        let works = locked(&self.works).take().unwrap_or_default();
        for work in &works {
            work.abort();
        }
        let gone = async {
            while !works.iter().all(AbortHandle::is_finished) || local::is_there(&self.home).await {
                sleep(LOOK).await;
            }
        };
        let _ = timeout(LONGEST_END, gone).await;
        locked(&self.lock).take();
    }

    /// Whoever still listens hears that it's over.
    pub(crate) fn hangs_up(&self) {
        if let Some(staying) = self.on.send_replace(None) {
            staying.is_gone();
        }
    }

    fn holds(&self, work: AbortHandle) {
        match &mut *locked(&self.works) {
            Some(works) => {
                works.retain(|work| !work.is_finished());
                works.push(work);
            }
            None => work.abort(),
        }
    }
}

fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}
