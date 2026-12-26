//! The programs on this computer that are in a lobby, or watching for one, and what
//! brings them back after the line to Astral drops.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use shared::{FromAstral, Heard, LARGEST_SAID, Outbox, Play, Say, ToAstral, Why};

// A program that says more than this while Astral is away hears that it's too much.
const MOST_KEPT: usize = 1024 * 1024;

/// What waits to go to Astral. A newer place of the same program replaces an older.
pub type ToSend = Outbox<u32>;
/// What waits for one program. A newer place of the same person replaces an older.
pub type ToHear = Outbox<String>;

#[derive(Default)]
pub struct Talks {
    now: Mutex<Now>,
}

#[derive(Default)]
struct Now {
    last: u32,
    /// None while Astral can't be reached.
    line: Option<Arc<ToSend>>,
    talks: HashMap<u32, Talk>,
}

struct Talk {
    hears: Arc<ToHear>,
    watching: bool,
    seat: Option<Seat>,
}

/// Where a program is, as Astral said it.
struct Seat {
    lobby: String,
    chair: String,
    run: String,
    after: u64,
    /// False between a new line and Astral giving the seat back.
    back: bool,
    said: u64,
    /// Said, and Astral doesn't have it yet.
    kept: VecDeque<(u64, Say)>,
    size: usize,
}

impl Talks {
    pub fn open(&self) -> (u32, Arc<ToHear>) {
        let mut now = self.now();
        now.last += 1;
        let number = now.last;
        let hears = Arc::new(ToHear::default());
        let connected = now.line.is_some();
        tell(&hears, &Heard::Line { connected });
        let talk = Talk {
            hears: hears.clone(),
            watching: false,
            seat: None,
        };
        now.talks.insert(number, talk);
        (number, hears)
    }

    /// The program is gone. Astral keeps its seat for a while.
    pub fn close(&self, number: u32) {
        let mut now = self.now();
        now.talks.remove(&number);
        if let Some(line) = &now.line {
            send(line, &ToAstral::Closed { talk: number });
        }
    }

    /// Whether a dropped line has to be noticed soon.
    pub fn play(&self) -> bool {
        self.now().talks.values().any(|talk| talk.seat.is_some())
    }

    /// What a program asks for.
    pub fn asked(&self, number: u32, play: Play) {
        let mut now = self.now();
        let line = now.line.clone();
        let Some(talk) = now.talks.get_mut(&number) else {
            return;
        };
        let word = play.word();
        let ready = talk.seat.as_ref().is_none_or(|seat| seat.back);
        let there = line.as_deref().filter(|_| ready);
        let went = match play {
            Play::Say(say) => talk.say(number, say, there),
            Play::Watch => {
                talk.watching = true;
                if let Some(line) = &line {
                    ask(line, number, Play::Watch);
                }
                Ok(())
            }
            // An old place is no use to anyone once the line is back.
            Play::Place(_) => {
                if let Some(line) = there {
                    let talk = number;
                    line.place(number, text(&ToAstral::Play { talk, play }));
                }
                Ok(())
            }
            play => match there {
                Some(line) => {
                    ask(line, number, play);
                    Ok(())
                }
                None => Err(Why::NotConnected),
            },
        };
        if let Err(why) = went {
            let to = word.to_string();
            tell(&talk.hears, &Heard::No { to, why });
        }
    }

    /// A line that is nothing this `cup` knows.
    pub fn not_understood(&self, number: u32) {
        if let Some(talk) = self.now().talks.get(&number) {
            let (to, why) = (String::new(), Why::NotUnderstood);
            tell(&talk.hears, &Heard::No { to, why });
        }
    }

    pub fn heard(&self, said: FromAstral) {
        let mut now = self.now();
        let line = now.line.clone();
        match said {
            FromAstral::Hello { .. } | FromAstral::Friends(_) => {}
            FromAstral::Seated {
                talk: number,
                lobby,
                chair,
                run,
                after,
                got,
            } => {
                let Some(talk) = now.talks.get_mut(&number) else {
                    return;
                };
                if talk.seat.as_ref().is_some_and(|seat| !seat.back) {
                    tell(&talk.hears, &Heard::Line { connected: true });
                }
                // What was said before Astral started again is no use to it now.
                let same = talk.seat.take_if(|seat| seat.run == run && !seat.back);
                let (said, kept, size) = match same {
                    Some(seat) => (seat.said, seat.kept, seat.size),
                    None => (0, VecDeque::new(), 0),
                };
                let seat = talk.seat.insert(Seat {
                    lobby,
                    chair,
                    run,
                    after,
                    back: true,
                    said,
                    kept,
                    size,
                });
                seat.arrived(got);
                if let Some(line) = line {
                    for (count, say) in &seat.kept {
                        send_say(&line, number, *count, say);
                    }
                }
            }
            FromAstral::Got {
                talk: number,
                count,
            } => {
                let talk = now.talks.get_mut(&number);
                if let Some(seat) = talk.and_then(|talk| talk.seat.as_mut()) {
                    seat.arrived(count);
                }
            }
            FromAstral::Heard {
                talk: number,
                n,
                heard,
            } => {
                if let Some(talk) = now.talks.get_mut(&number) {
                    talk.heard(n, &heard);
                }
            }
        }
    }

    /// Everyone goes back to where they were.
    pub fn connected(&self, line: Arc<ToSend>) {
        let mut now = self.now();
        for (number, talk) in &mut now.talks {
            if talk.watching {
                ask(&line, *number, Play::Watch);
            }
            match &talk.seat {
                Some(seat) => send(
                    &line,
                    &ToAstral::Back {
                        talk: *number,
                        lobby: seat.lobby.clone(),
                        chair: seat.chair.clone(),
                        run: seat.run.clone(),
                        after: seat.after,
                    },
                ),
                None => tell(&talk.hears, &Heard::Line { connected: true }),
            }
        }
        now.line = Some(line);
    }

    pub fn disconnected(&self) {
        let mut now = self.now();
        now.line = None;
        for talk in now.talks.values_mut() {
            // One that never got back hasn't heard that it was there.
            if talk.seat.as_ref().is_none_or(|seat| seat.back) {
                tell(&talk.hears, &Heard::Line { connected: false });
            }
            if let Some(seat) = &mut talk.seat {
                seat.back = false;
            }
        }
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Talk {
    fn say(&mut self, number: u32, say: Say, line: Option<&ToSend>) -> Result<(), Why> {
        let seat = self.seat.as_mut().ok_or(Why::NotInOne)?;
        if say.what.len() > LARGEST_SAID || seat.size + say.what.len() > MOST_KEPT {
            return Err(Why::TooMuch);
        }
        seat.said += 1;
        if let Some(line) = line {
            send_say(line, number, seat.said, &say);
        }
        seat.size += say.what.len();
        seat.kept.push_back((seat.said, say));
        Ok(())
    }

    fn heard(&mut self, n: Option<u64>, heard: &Heard) {
        if let (Some(seat), Some(n)) = (&mut self.seat, n) {
            seat.after = seat.after.max(n);
        }
        match heard {
            Heard::Gone { .. } => {
                // Their place was gone before this line was theirs again.
                if self.seat.take().is_some_and(|seat| !seat.back) {
                    tell(&self.hears, &Heard::Line { connected: true });
                }
                tell(&self.hears, heard);
            }
            Heard::Place { from, .. } => self.hears.place(from.clone(), text(heard)),
            _ => tell(&self.hears, heard),
        }
    }
}

impl Seat {
    fn arrived(&mut self, got: u64) {
        while let Some((_, say)) = self.kept.pop_front_if(|(count, _)| *count <= got) {
            self.size -= say.what.len();
        }
    }
}

fn ask(line: &ToSend, talk: u32, play: Play) {
    send(line, &ToAstral::Play { talk, play });
}

fn send_say(line: &ToSend, talk: u32, count: u64, say: &Say) {
    let say = say.clone();
    send(line, &ToAstral::Say { talk, count, say });
}

fn send(line: &ToSend, what: &ToAstral) {
    line.sure(text(what));
}

fn tell(hears: &ToHear, heard: &Heard) {
    hears.sure(text(heard));
}

fn text(what: &impl serde::Serialize) -> String {
    serde_json::to_string(what).expect("only words and numbers")
}
