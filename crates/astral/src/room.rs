//! A lobby as it is right now: which lines its people are on, and what was said lately.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use shared::{End, FromAstral, Heard, Outbox, Play, Say, Why};

use crate::lobby::Lobby;
use crate::lobby_file::Match;

// What someone whose line drops can still catch up on.
const MOST_SAID: usize = 512;
const LARGEST: usize = 1024 * 1024;

/// What waits for one `cup`. A place is replaced by a newer one from the same person.
pub type Out = Outbox<(u32, String)>;

/// One program on someone's computer.
#[derive(Clone)]
pub struct Hearer {
    pub talk: u32,
    pub out: Arc<Out>,
}

impl Hearer {
    pub fn tell(&self, heard: Heard) {
        self.numbered(None, heard);
    }

    pub fn no(&self, to: &Play, why: Why) {
        let to = to.word().to_string();
        self.tell(Heard::No { to, why });
    }

    pub fn send(&self, what: &FromAstral) {
        self.out.sure(text(what));
    }

    fn numbered(&self, n: Option<u64>, heard: Heard) {
        let talk = self.talk;
        self.send(&FromAstral::Heard { talk, n, heard });
    }

    fn is(&self, other: &Self) -> bool {
        self.talk == other.talk && Arc::ptr_eq(&self.out, &other.out)
    }
}

pub fn text(what: &FromAstral) -> String {
    serde_json::to_string(what).expect("only words and numbers")
}

pub struct Room {
    pub lobby: Lobby,
    pub kept: Option<Match>,
    /// The match on disk is older.
    pub unsaved: bool,
    pub over: bool,
    chairs: HashMap<String, Chair>,
    said: VecDeque<Said>,
    size: usize,
    n: u64,
    /// Everything up to this one is forgotten.
    forgotten: u64,
}

/// Someone's place, which waits for them when their line drops.
#[derive(Default)]
struct Chair {
    got: u64,
    /// The host's number they were given the kept match for.
    given: u64,
    hearer: Option<Hearer>,
}

struct Said {
    n: u64,
    to: Vec<String>,
    heard: Heard,
    size: usize,
}

impl Room {
    pub fn new(lobby: Lobby, kept: Option<Match>) -> Self {
        Self {
            lobby,
            kept,
            unsaved: false,
            over: false,
            chairs: HashMap::new(),
            said: VecDeque::new(),
            size: 0,
            n: 0,
            forgotten: 0,
        }
    }

    /// A program comes in. Another one of theirs is out.
    pub fn sit(&mut self, person: &str, run: &str, hearer: Hearer) {
        if let Some(older) = self.chairs.remove(person) {
            older.tell(Heard::Gone {
                why: End::Elsewhere,
            });
        }
        self.sit_down(person, run, hearer, self.n);
    }

    /// The same program on a new line. False when another one has their place now.
    pub fn sit_again(&mut self, person: &str, run: &str, hearer: Hearer, had: Had) -> bool {
        if !self.has(person, &had.chair) {
            return false;
        }
        // Astral started again, and what was said before is gone with it.
        if had.run != run {
            self.chairs.remove(person);
        }
        let knows_all = had.run == run && (self.forgotten..=self.n).contains(&had.after);
        let after = if knows_all { had.after } else { self.n };
        self.sit_down(person, run, hearer.clone(), after);
        if !knows_all {
            hearer.tell(Heard::Behind);
        }
        for said in &self.said {
            if said.n > after && said.to.iter().any(|to| to == person) {
                hearer.numbered(Some(said.n), said.heard.clone());
            }
        }
        true
    }

    fn sit_down(&mut self, person: &str, run: &str, hearer: Hearer, after: u64) {
        let sitting = self.lobby.sitting(person);
        let id = sitting.map(|one| one.chair.clone()).unwrap_or_default();
        let chair = self.chairs.entry(person.to_string()).or_default();
        chair.given = 0;
        hearer.send(&FromAstral::Seated {
            talk: hearer.talk,
            lobby: self.lobby.id.clone(),
            chair: id,
            run: run.to_string(),
            after,
            got: chair.got,
        });
        chair.hearer = Some(hearer);
    }

    pub fn has(&self, person: &str, chair: &str) -> bool {
        let sitting = self.lobby.sitting(person);
        !self.over && sitting.is_some_and(|one| one.chair == chair)
    }

    /// Their line is gone. False when they are on another one already.
    pub fn drop_line(&mut self, person: &str, hearer: &Hearer) -> bool {
        let Some(chair) = self.chairs.get_mut(person) else {
            return false;
        };
        let theirs = chair.hearer.as_ref().is_some_and(|now| now.is(hearer));
        if theirs {
            chair.hearer = None;
        }
        theirs
    }

    /// Everyone sees how it is now, and whoever hosts gets the match that was kept.
    pub fn show(&mut self) {
        for (person, chair) in &mut self.chairs {
            chair.tell(Heard::Lobby(self.lobby.shown(person)));
            let hosts = *person == self.lobby.host && chair.given != self.lobby.number;
            if let Some(kept) = &self.kept
                && hosts
                && chair.hearer.is_some()
            {
                chair.given = self.lobby.number;
                chair.tell(Heard::Kept {
                    host: kept.number,
                    version: kept.version,
                    block: kept.block.clone(),
                });
            }
        }
    }

    /// Whoever isn't in the lobby any more has no chair either.
    pub fn clear(&mut self, left: Option<&str>) {
        let (lobby, over) = (&self.lobby, self.over);
        self.chairs.retain(|person, chair| {
            let stays = !over && lobby.sitting(person).is_some();
            if !stays {
                let left = left == Some(person);
                let why = if left { End::Left } else { End::Over };
                chair.tell(Heard::Gone { why });
            }
            stays
        });
    }

    /// Once for each `count`, however often it comes.
    pub fn is_new(&mut self, person: &str, count: u64) -> bool {
        let Some(chair) = self.chairs.get_mut(person) else {
            return false;
        };
        let new = count > chair.got;
        chair.got = chair.got.max(count);
        if let Some(hearer) = &chair.hearer {
            hearer.send(&FromAstral::Got {
                talk: hearer.talk,
                count: chair.got,
            });
        }
        new
    }

    pub fn say(&mut self, from: &str, say: Say) -> Result<(), Why> {
        let to = self.lobby.hears(from, &say.to, say.host)?;
        let size = say.what.len();
        let heard = Heard::Said {
            from: from.to_string(),
            host: say.host,
            what: say.what,
        };
        self.n += 1;
        for person in &to {
            if let Some(hearer) = self.hearer(person) {
                hearer.numbered(Some(self.n), heard.clone());
            }
        }
        self.size += size;
        self.said.push_back(Said {
            n: self.n,
            to,
            heard,
            size,
        });
        while self.said.len() > MOST_SAID || self.size > LARGEST {
            let Some(oldest) = self.said.pop_front() else {
                break;
            };
            self.size -= oldest.size;
            self.forgotten = oldest.n;
        }
        Ok(())
    }

    pub fn place(&self, from: &str, say: Say) -> Result<(), Why> {
        let to = self.lobby.hears(from, &say.to, say.host)?;
        let heard = Heard::Place {
            from: from.to_string(),
            host: say.host,
            what: say.what,
        };
        for hearer in to.iter().filter_map(|person| self.hearer(person)) {
            let talk = hearer.talk;
            let place = FromAstral::Heard {
                talk,
                n: None,
                heard: heard.clone(),
            };
            let key = (talk, from.to_string());
            hearer.out.place(key, text(&place));
        }
        Ok(())
    }

    /// An older one than what's there changes nothing.
    pub fn keep(&mut self, from: &str, newer: Match) -> Result<(), Why> {
        self.lobby.is_host(from, newer.number)?;
        let is_newer = |old: &Match| (newer.number, newer.version) > (old.number, old.version);
        if self.kept.as_ref().is_none_or(is_newer) {
            if let Some(chair) = self.chairs.get_mut(from) {
                chair.given = newer.number;
            }
            self.kept = Some(newer);
            self.unsaved = true;
        }
        Ok(())
    }

    fn hearer(&self, person: &str) -> Option<&Hearer> {
        self.chairs.get(person)?.hearer.as_ref()
    }
}

/// What a `cup` remembers from before its line dropped.
pub struct Had {
    pub chair: String,
    pub run: String,
    pub after: u64,
}

impl Chair {
    fn tell(&self, heard: Heard) {
        if let Some(hearer) = &self.hearer {
            hearer.tell(heard);
        }
    }
}
