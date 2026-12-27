//! The programs on this computer that hear of calls, and what brings them back into one
//! after the line to Astral drops. The call itself goes on without Astral.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use shared::{
    Call, CallEnd, CallHeard, CallNow, CallSeat, CallWhy, FromAstral, LARGEST_PASSED, Outbox,
    ToAstral,
};
use tokio::sync::Notify;

use crate::talks::ToSend;

/// What waits for one program.
pub type ToTell = Outbox<()>;

#[derive(Default)]
pub struct Calls {
    now: Mutex<Now>,
    /// Somebody here isn't in a call any more.
    over: Notify,
}

#[derive(Default)]
struct Now {
    last: u32,
    /// None while Astral can't be reached.
    line: Option<Arc<ToSend>>,
    finder: Option<String>,
    phones: HashMap<u32, Phone>,
    /// Left while Astral couldn't be told.
    left: Vec<CallSeat>,
}

struct Phone {
    hears: Arc<ToTell>,
    seat: Option<CallSeat>,
    /// The last it was told.
    shown: CallNow,
}

impl Calls {
    pub fn open(&self) -> (u32, Arc<ToTell>) {
        let mut now = self.now();
        now.last += 1;
        let talk = now.last;
        let hears = Arc::new(ToTell::default());
        let phone = Phone {
            hears: hears.clone(),
            seat: None,
            shown: CallNow {
                finder: now.finder.clone(),
                ..CallNow::default()
            },
        };
        phone.line(now.line.is_some());
        match &now.line {
            Some(line) => send(line, &ToAstral::Calls { talk, seat: None }),
            None => phone.show(),
        }
        now.phones.insert(talk, phone);
        (talk, hears)
    }

    /// The program closed, and so left any call.
    pub fn close(&self, talk: u32) {
        let mut now = self.now();
        let phone = now.phones.remove(&talk);
        match &now.line {
            Some(line) => send(line, &ToAstral::CallsClosed { talk }),
            None => now.left.extend(phone.and_then(|phone| phone.seat)),
        }
    }

    /// `cup` goes off. Returns once Astral knows that nobody here is in a call any more.
    pub async fn off(&self) {
        {
            let now = self.now();
            let Some(line) = &now.line else {
                return;
            };
            for seat in now.phones.values().filter_map(|phone| phone.seat.clone()) {
                send(line, &ToAstral::LeaveCall { seat });
            }
        }
        while self.in_one() {
            self.over.notified().await;
        }
    }

    /// Whether a dropped line has to be noticed soon.
    pub fn in_one(&self) -> bool {
        self.now().phones.values().any(|phone| phone.seat.is_some())
    }

    /// What a program asks for.
    pub fn asked(&self, talk: u32, call: Call) {
        let mut now = self.now();
        let line = now.line.clone();
        let Some(phone) = now.phones.get_mut(&talk) else {
            return;
        };
        let why = match (&call, line) {
            (Call::Pass { words, .. }, _) if words.len() > LARGEST_PASSED => CallWhy::TooMuch,
            (_, Some(line)) => {
                send(&line, &ToAstral::Call { talk, call });
                return;
            }
            (Call::Leave, None) => match phone.leave() {
                Some(seat) => {
                    now.left.push(seat);
                    return;
                }
                None => CallWhy::NotInOne,
            },
            (_, None) => CallWhy::NotConnected,
        };
        let to = call.word().to_string();
        phone.tell(&CallHeard::No { to, why });
    }

    /// A line that is nothing this `cup` knows.
    pub fn not_understood(&self, talk: u32) {
        if let Some(phone) = self.now().phones.get(&talk) {
            let (to, why) = (String::new(), CallWhy::NotUnderstood);
            phone.tell(&CallHeard::No { to, why });
        }
    }

    pub fn heard(&self, said: FromAstral) {
        let mut now = self.now();
        let finder = now.finder.clone();
        match said {
            FromAstral::InCall { talk, seat } => {
                if let Some(phone) = now.phones.get_mut(&talk) {
                    phone.seat = Some(seat);
                }
            }
            FromAstral::Call { talk, heard } => {
                let Some(phone) = now.phones.get_mut(&talk) else {
                    return;
                };
                match heard {
                    CallHeard::Now(shown) => {
                        phone.shown = CallNow { finder, ..shown };
                        phone.show();
                    }
                    heard => {
                        if let CallHeard::Over { call, .. } = &heard {
                            phone.seat.take_if(|seat| seat.call == *call);
                            self.over.notify_one();
                        }
                        phone.tell(&heard);
                    }
                }
            }
            // Never sent on to here.
            _ => {}
        }
    }

    /// Everyone goes back to where they were.
    pub fn connected(&self, line: Arc<ToSend>, finder: Option<SocketAddr>) {
        let mut now = self.now();
        now.finder = finder.map(|finder| format!("stun:{finder}"));
        for seat in now.left.drain(..) {
            send(&line, &ToAstral::LeaveCall { seat });
        }
        for (talk, phone) in &now.phones {
            phone.line(true);
            let (talk, seat) = (*talk, phone.seat.clone());
            send(&line, &ToAstral::Calls { talk, seat });
        }
        now.line = Some(line);
    }

    /// Nobody can pick up now, and whoever is in a call stays in it.
    pub fn disconnected(&self) {
        let mut now = self.now();
        now.line = None;
        for phone in now.phones.values_mut() {
            phone.line(false);
            phone.shown.rings.clear();
            if let Some(call) = &mut phone.shown.call {
                call.asked.clear();
            }
            phone.show();
        }
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Phone {
    fn leave(&mut self) -> Option<CallSeat> {
        let seat = self.seat.take()?;
        self.tell(&CallHeard::Over {
            call: seat.call.clone(),
            why: CallEnd::Left,
        });
        self.shown.call = None;
        self.show();
        Some(seat)
    }

    fn line(&self, connected: bool) {
        self.tell(&CallHeard::Line { connected });
    }

    fn show(&self) {
        self.tell(&CallHeard::Now(self.shown.clone()));
    }

    fn tell(&self, heard: &CallHeard) {
        self.hears.sure(text(heard));
    }
}

fn send(line: &ToSend, what: &ToAstral) {
    line.sure(text(what));
}

fn text(what: &impl serde::Serialize) -> String {
    serde_json::to_string(what).expect("only words and numbers")
}
