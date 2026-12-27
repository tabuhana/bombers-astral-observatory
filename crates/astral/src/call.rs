//! What holds for one call: who is in it, whom it rings, and what is left of it in chats.

use shared::{CallEnd, CallPerson, CallWhy, Caller, InCall, MOST_IN_CALL, Ringing, Rung};

use crate::store::Person;

/// How long things wait, in seconds.
#[derive(Debug, Clone, Copy)]
pub struct CallWaits {
    pub ring: i64,
    /// Someone whose line is gone.
    pub back: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    pub video: bool,
    /// When a second one came in.
    pub since: Option<i64>,
    /// When Astral last looked. After starting again that's how long it surely went on.
    pub seen: i64,
    pub people: Vec<There>,
    pub rings: Vec<Ring>,
    /// What to write in chats, and who is out of it, since the last time it was settled.
    pub ended: Vec<Ended>,
    pub out: Vec<(String, CallEnd)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct There {
    pub person: Person,
    /// Another one for every program that comes in, so an older one can't take it back.
    pub chair: String,
    pub came: u64,
    pub away: Option<Away>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Away {
    pub since: i64,
    pub until: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    pub by: Person,
    pub to: Person,
    pub until: i64,
    pub answer: Answer,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Answer {
    Waits,
    /// Whoever rang isn't told, and it goes on for them.
    Refused,
    PickedUp {
        since: i64,
    },
}

/// One ring, once the two aren't in the call together any more.
#[derive(Debug, Clone, PartialEq)]
pub struct Ended {
    pub by: String,
    pub to: String,
    pub video: bool,
    /// None when nobody picked up.
    pub lasted: Option<i64>,
    /// The friend picked up or said no.
    pub known: bool,
}

impl Ring {
    fn goes_on(&self) -> bool {
        !matches!(self.answer, Answer::PickedUp { .. })
    }
}

impl Call {
    pub fn new(id: String, video: bool, now: i64) -> Self {
        Self {
            id,
            video,
            since: None,
            seen: now,
            people: Vec::new(),
            rings: Vec::new(),
            ended: Vec::new(),
            out: Vec::new(),
        }
    }

    pub fn has(&self, person: &str) -> Option<&There> {
        self.people.iter().find(|one| one.person.id == person)
    }

    /// The ring that reaches this person.
    pub fn rings(&self, person: &str) -> Option<&Ring> {
        let mut rings = self.rings.iter();
        rings.find(|ring| ring.to.id == person && ring.answer == Answer::Waits)
    }

    /// The same, or one they said no to that still goes on for this friend of theirs.
    pub fn rung_by(&self, friend: &str, person: &str) -> bool {
        let mut rings = self.rings.iter();
        rings.any(|ring| ring.by.id == friend && ring.to.id == person && ring.goes_on())
    }

    pub fn ring(&mut self, by: Person, to: Person, until: i64) -> Result<(), CallWhy> {
        let waited_for = self.rings.iter().filter(|ring| ring.goes_on());
        if self.has(&to.id).is_some() || waited_for.clone().any(|ring| ring.to.id == to.id) {
            return Err(CallWhy::ThereAlready);
        }
        if self.people.len() + waited_for.count() >= MOST_IN_CALL {
            return Err(CallWhy::Full);
        }
        self.rings.push(Ring {
            by,
            to,
            until,
            answer: Answer::Waits,
        });
        Ok(())
    }

    /// Whoever comes in is the newest.
    pub fn come(&mut self, person: Person, chair: String, now: i64, millis: u64) {
        let came = self.next(millis);
        for ring in &mut self.rings {
            if ring.to.id == person.id && ring.goes_on() {
                ring.answer = Answer::PickedUp { since: now };
            }
        }
        if !self.people.is_empty() {
            self.since.get_or_insert(now);
        }
        self.people.push(There {
            person,
            chair,
            came,
            away: None,
        });
    }

    pub fn come_back(&mut self, person: &str, millis: u64) {
        let came = self.next(millis);
        if let Some(there) = self.there(person) {
            there.came = came;
            there.away = None;
        }
    }

    pub fn drop(&mut self, person: &str, away: Away) {
        if let Some(there) = self.there(person) {
            there.away = Some(away);
        }
    }

    pub fn refuse(&mut self, person: &str) {
        for ring in &mut self.rings {
            if ring.to.id == person && ring.answer == Answer::Waits {
                ring.answer = Answer::Refused;
            }
        }
    }

    /// What they rang and nobody picked up yet ends with them.
    pub fn leave(&mut self, person: &str, why: CallEnd, now: i64) {
        let Some(place) = self.people.iter().position(|one| one.person.id == person) else {
            return;
        };
        let left = self.people.remove(place);
        let now = left.away.map_or(now, |away| away.since);
        self.out.push((left.person.id, why));
        self.end(now, |ring| {
            ring.by.id == person || (ring.to.id == person && !ring.goes_on())
        });
    }

    /// These two aren't friends any more. Nothing of it is left in a chat.
    pub fn part(&mut self, one: &str, other: &str) {
        self.rings.retain(|ring| {
            let two = (ring.by.id.as_str(), ring.to.id.as_str());
            !ring.goes_on() || (two != (one, other) && two != (other, one))
        });
    }

    pub fn time_passes(&mut self, now: i64) {
        self.end(now, |ring| ring.goes_on() && ring.until <= now);
        let late = |there: &&There| there.away.is_some_and(|away| away.until <= now);
        let late = self.people.iter().filter(late);
        let late: Vec<String> = late.map(|there| there.person.id.clone()).collect();
        for person in late {
            self.leave(&person, CallEnd::Gone, now);
        }
    }

    /// Whoever is alone in it and waits for nobody is out too.
    pub fn is_over(&mut self, now: i64) -> bool {
        if self.people.len() > 1 || self.rings.iter().any(Ring::goes_on) {
            return false;
        }
        if let Some(last) = self.people.first() {
            let last = last.person.id.clone();
            let why = match self.since {
                Some(_) => CallEnd::Done,
                None => CallEnd::Nobody,
            };
            self.leave(&last, why, now);
        }
        true
    }

    fn end(&mut self, now: i64, which: impl Fn(&Ring) -> bool) {
        let video = self.video;
        let over = self.rings.extract_if(.., |ring| which(ring));
        self.ended.extend(over.map(|ring| Ended {
            by: ring.by.id,
            to: ring.to.id,
            video,
            lasted: match ring.answer {
                Answer::PickedUp { since } => Some((now - since).max(0)),
                _ => None,
            },
            known: ring.answer != Answer::Waits,
        }));
    }

    fn there(&mut self, person: &str) -> Option<&mut There> {
        self.people.iter_mut().find(|one| one.person.id == person)
    }

    /// Always a higher one, whatever the clock does.
    fn next(&self, millis: u64) -> u64 {
        let highest = self.people.iter().map(|one| one.came).max();
        millis.max(highest.unwrap_or(0) + 1)
    }

    /// Everyone who sees something of it.
    pub fn reaches(&self) -> impl Iterator<Item = &str> {
        let people = self.people.iter().map(|one| one.person.id.as_str());
        people.chain(self.rings.iter().map(|ring| ring.to.id.as_str()))
    }

    pub fn shown(&self, you: &str) -> InCall {
        let people = self.people.iter().map(|one| Caller {
            id: one.person.id.clone(),
            name: one.person.name.clone(),
            here: one.away.is_none(),
            came: one.came,
        });
        let asked = self.rings.iter().filter(|ring| ring.goes_on());
        let asked = asked.map(|ring| Rung {
            id: ring.to.id.clone(),
            name: ring.to.name.clone(),
            until: ring.until,
        });
        InCall {
            call: self.id.clone(),
            you: you.to_string(),
            video: self.video,
            since: self.since,
            people: people.collect(),
            asked: asked.collect(),
        }
    }

    pub fn ringing(&self, ring: &Ring) -> Ringing {
        let others = self.people.iter().map(|one| &one.person);
        let others = others.filter(|person| person.id != ring.by.id);
        Ringing {
            call: self.id.clone(),
            from: ring.by.id.clone(),
            name: ring.by.name.clone(),
            video: self.video,
            until: ring.until,
            people: others
                .map(|person| CallPerson {
                    id: person.id.clone(),
                    name: person.name.clone(),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str) -> Person {
        Person {
            id: name.to_lowercase(),
            name: name.to_string(),
        }
    }

    /// Anju is in it, and rings Kafei until 30.
    fn call() -> Call {
        let mut call = Call::new("one".to_string(), true, 0);
        call.come(person("Anju"), "chair".to_string(), 0, 1000);
        call.ring(person("Anju"), person("Kafei"), 30).unwrap();
        call
    }

    fn comes(call: &mut Call, name: &str, now: i64) {
        call.come(person(name), format!("{name}'s"), now, now as u64 * 1000);
    }

    fn ended(lasted: Option<i64>, known: bool) -> Vec<Ended> {
        vec![Ended {
            by: "anju".to_string(),
            to: "kafei".to_string(),
            video: true,
            lasted,
            known,
        }]
    }

    fn out(all: &[(&str, CallEnd)]) -> Vec<(String, CallEnd)> {
        let all = all.iter().map(|(who, why)| (who.to_string(), *why));
        all.collect()
    }

    #[test]
    fn nobody_picks_up() {
        let mut call = call();
        call.time_passes(29);
        assert!(!call.is_over(29) && call.rings("kafei").is_some());
        call.time_passes(30);
        assert!(call.is_over(30));
        assert_eq!(call.ended, ended(None, false));
        assert_eq!(call.out, out(&[("anju", CallEnd::Nobody)]));
    }

    #[test]
    fn saying_no_only_stops_the_ringing() {
        let mut call = call();
        let before = call.shown("anju");
        call.refuse("kafei");
        assert!(call.rings("kafei").is_none());
        assert_eq!(call.shown("anju"), before);
        assert_eq!(
            call.ring(person("Anju"), person("Kafei"), 40),
            Err(CallWhy::ThereAlready)
        );
        assert!(call.rung_by("anju", "kafei"), "they can still call back");
        call.time_passes(30);
        assert!(call.is_over(30));
        assert_eq!(call.ended, ended(None, true));
        assert_eq!(call.out, out(&[("anju", CallEnd::Nobody)]));
    }

    #[test]
    fn it_lasts_as_long_as_the_two_are_in_it() {
        let mut call = call();
        comes(&mut call, "Kafei", 10);
        assert_eq!(call.since, Some(10));
        call.time_passes(100);
        assert!(!call.is_over(100) && call.ended.is_empty());
        call.leave("anju", CallEnd::Left, 75);
        assert!(call.is_over(75));
        assert_eq!(call.ended, ended(Some(65), true));
        let both = [("anju", CallEnd::Left), ("kafei", CallEnd::Done)];
        assert_eq!(call.out, out(&both));
    }

    #[test]
    fn a_place_waits_for_a_line_and_not_for_ever() {
        let mut call = call();
        comes(&mut call, "Kafei", 10);
        let came = call.has("kafei").unwrap().came;
        let away = Away {
            since: 20,
            until: 50,
        };
        call.drop("kafei", away);
        call.time_passes(49);
        assert!(!call.is_over(49) && !call.shown("anju").people[1].here);
        call.come_back("kafei", 0);
        assert!(
            call.has("kafei").unwrap().came > came,
            "whatever the clock says"
        );

        call.drop("kafei", away);
        call.time_passes(50);
        assert!(call.is_over(50));
        assert_eq!(call.ended, ended(Some(10), true), "until the line was gone");
    }

    #[test]
    fn four_at_most_and_whoever_is_rung_counts() {
        let mut call = call();
        comes(&mut call, "Kafei", 10);
        call.ring(person("Kafei"), person("Cremia"), 40).unwrap();
        call.ring(person("Anju"), person("Romani"), 40).unwrap();
        let full = call.ring(person("Anju"), person("Gorman"), 40);
        assert_eq!(full, Err(CallWhy::Full));
        let there = call.ring(person("Anju"), person("Kafei"), 40);
        assert_eq!(there, Err(CallWhy::ThereAlready));

        let ring = call.rings("cremia").unwrap();
        let ringing = call.ringing(ring);
        assert_eq!((ringing.from.as_str(), ringing.people.len()), ("kafei", 1));

        // Whom Kafei rang is let go with him, and the others go on.
        call.leave("kafei", CallEnd::Left, 20);
        assert!(call.rings("cremia").is_none() && call.rings("romani").is_some());
        assert!(!call.is_over(20));
        assert_eq!(call.ended.len(), 2);
    }

    #[test]
    fn a_ring_ends_with_the_friendship_and_leaves_nothing() {
        let mut call = call();
        call.part("kafei", "anju");
        assert!(call.is_over(5) && call.ended.is_empty());
        assert_eq!(call.out, out(&[("anju", CallEnd::Nobody)]));
    }
}
