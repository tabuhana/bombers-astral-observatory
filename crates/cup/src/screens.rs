//! The programs on this computer that show someone their friends.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use shared::{Friends, News, Outbox, ToAstral};

use crate::talks::ToSend;

/// What waits for one of them.
pub type ToShow = Outbox<()>;

#[derive(Default)]
pub struct Screens {
    now: Mutex<Now>,
}

#[derive(Default)]
struct Now {
    last: u32,
    /// None while Astral can't be reached.
    line: Option<Arc<ToSend>>,
    /// Whether Astral was asked over this line. It goes on telling until the line ends.
    asked: bool,
    friends: Option<Friends>,
    screens: HashMap<u32, Arc<ToShow>>,
}

impl Screens {
    pub fn open(&self) -> (u32, Arc<ToShow>) {
        let mut now = self.now();
        now.last += 1;
        let number = now.last;
        let shows = Arc::new(ToShow::default());
        let connected = now.line.is_some();
        tell(&shows, &News::Line { connected });
        // One from before the line dropped is old, and a new one is on its way.
        if let Some(friends) = &now.friends
            && (now.asked || !connected)
        {
            tell(&shows, &News::Friends(friends.clone()));
        }
        now.screens.insert(number, shows.clone());
        now.ask();
        (number, shows)
    }

    pub fn close(&self, number: u32) {
        self.now().screens.remove(&number);
    }

    pub fn friends(&self, friends: Friends) {
        let mut now = self.now();
        now.tell(&News::Friends(friends.clone()));
        now.friends = Some(friends);
    }

    pub fn connected(&self, line: Arc<ToSend>) {
        let mut now = self.now();
        now.line = Some(line);
        now.asked = false;
        now.tell(&News::Line { connected: true });
        if !now.screens.is_empty() {
            now.ask();
        }
    }

    pub fn disconnected(&self) {
        let mut now = self.now();
        now.line = None;
        now.asked = false;
        now.tell(&News::Line { connected: false });
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Now {
    fn ask(&mut self) {
        if let Some(line) = &self.line
            && !self.asked
        {
            let asks = serde_json::to_string(&ToAstral::Friends).expect("only words");
            line.sure(asks);
            self.asked = true;
        }
    }

    fn tell(&self, news: &News) {
        for shows in self.screens.values() {
            tell(shows, news);
        }
    }
}

fn tell(shows: &ToShow, news: &News) {
    shows.sure(serde_json::to_string(news).expect("only words and numbers"));
}
