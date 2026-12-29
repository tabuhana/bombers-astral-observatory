//! What is there while `cup` is on: the line to Astral, and whoever here uses it.

use std::pin::pin;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use tokio::sync::{Notify, watch};
use tokio::time::{sleep, timeout};

use crate::Home;
use crate::astral::Astral;
use crate::line::Line;
use crate::local::{Answer, Ask};
use crate::programs::Programs;
use crate::stay::Began;

const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
// Someone else hosts a match 10 seconds after its host is gone, and a call waits 30.
const LONGEST_WAIT_PLAYING: Duration = Duration::from_secs(4);

const GOODBYE: Duration = Duration::from_secs(1);

pub struct Staying {
    now: Mutex<Answer>,
    pub name: String,
    astral: Astral,
    pub programs: Programs,
    pub over: Notify,
    gone: watch::Sender<bool>,
}

impl Staying {
    /// None when Astral doesn't accept the key.
    pub async fn begin(home: &Home, key: &str, with: Option<u32>) -> Result<Option<(Self, Line)>> {
        let Some(line) = Line::open(&home.astral, key).await? else {
            return Ok(None);
        };
        let name = line.name.clone();
        let staying = Self {
            now: Mutex::new(Answer::On {
                name: name.clone(),
                connected: true,
                with,
            }),
            name,
            astral: Astral::new(&home.astral, key)?,
            programs: Programs::new(&home.folder),
            over: Notify::new(),
            gone: watch::Sender::new(false),
        };
        line.is_there(&staying.programs);
        Ok(Some((staying, line)))
    }

    /// None when it ended because Astral doesn't accept the key any more.
    pub async fn run<T>(
        &self,
        home: &Home,
        key: &str,
        line: Line,
        over: impl Future<Output = T>,
    ) -> Option<T> {
        let mut line = pin!(self.keep(home, key, line));
        let ended = tokio::select! {
            ended = over => Some(ended),
            () = &mut line => None,
            () = self.programs.screens.upload(&self.astral) => None,
        };
        if ended.is_some() {
            let goodbye = timeout(GOODBYE, self.programs.calls.off());
            tokio::select! {
                _ = goodbye => {}
                () = line => {}
            }
        }
        self.programs.directs.off().await;
        self.is_gone();
        ended
    }

    /// Connects again whenever the line goes, until Astral refuses the key.
    async fn keep(&self, home: &Home, key: &str, mut line: Line) {
        loop {
            line.hold(&self.programs).await;
            self.connected_is(false);
            let mut wait = FIRST_WAIT;
            line = loop {
                sleep(wait).await;
                match Line::open(&home.astral, key).await {
                    Ok(Some(line)) => break line,
                    Ok(None) => return,
                    Err(_) => {
                        let longest = match self.programs.need_the_line() {
                            true => LONGEST_WAIT_PLAYING,
                            false => LONGEST_WAIT,
                        };
                        wait = (wait * 2).min(longest);
                    }
                }
            };
            self.connected_is(true);
            line.is_there(&self.programs);
        }
    }

    /// What has one answer. Turning on and off, and talks that go on, are for whoever
    /// holds this.
    pub async fn answer(&self, ask: Ask) -> Answer {
        match ask {
            Ask::Who => self.now().clone(),
            Ask::LetGo => {
                let mut now = self.now();
                if let Answer::On { with, .. } = &mut *now {
                    *with = None;
                }
                now.clone()
            }
            Ask::On => Answer::Began(Began::Already),
            Ask::Chat(what) => self.programs.screens.does(what).await.into(),
            Ask::ReadChat(what) => self.programs.screens.look_up(what).await.into(),
            Ask::Direct(what) => match self.programs.directs.does(what) {
                Ok(with) => Answer::Direct(with),
                Err(why) => Answer::Trouble(why),
            },
            ask => {
                let answer = self.astral.answer(ask).await;
                answer.unwrap_or_else(|why| Answer::Trouble(why.to_string()))
            }
        }
    }

    pub fn goes_with_another(&self) -> bool {
        matches!(*self.now(), Answer::On { with: Some(_), .. })
    }

    /// Whoever still listens hears no more.
    pub fn is_gone(&self) {
        self.gone.send_replace(true);
    }

    pub async fn until_gone(&self) {
        let _ = self.gone.subscribe().wait_for(|gone| *gone).await;
    }

    fn connected_is(&self, is: bool) {
        if let Answer::On { connected, .. } = &mut *self.now() {
            *connected = is;
        }
    }

    fn now(&self) -> MutexGuard<'_, Answer> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
