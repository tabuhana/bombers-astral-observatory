//! What holds for one lobby: who is in it, where they sit, and who hosts.

use shared::{Host, InLobby, Invited, Lobby as Shown, Make, Member, Why};

use crate::store::Person;

const MOST_INVITES: usize = 50;

/// How long things wait, in seconds.
#[derive(Debug, Clone, Copy)]
pub struct Waits {
    /// A host who is gone, before someone else hosts.
    pub host: i64,
    /// Someone who is gone while no match runs.
    pub seat: i64,
    pub invite: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lobby {
    pub id: String,
    pub made: Make,
    pub running: bool,
    pub host: String,
    pub number: u64,
    /// Whoever came first is first.
    pub people: Vec<Sitting>,
    pub invites: Vec<Asked>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sitting {
    pub person: Person,
    /// Another one for every program that comes in, so an older one can't take it back.
    pub chair: String,
    /// None while they wait for the next match.
    pub seat: Option<u8>,
    /// Since when their line is gone.
    pub away: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub person: Person,
    pub by: Person,
    pub since: i64,
    pub declined: bool,
}

impl Lobby {
    pub fn new(id: String, made: Make, host: Person, chair: String) -> Self {
        Self {
            id,
            made,
            running: false,
            host: host.id.clone(),
            number: 1,
            people: vec![Sitting {
                person: host,
                chair,
                seat: Some(0),
                away: None,
            }],
            invites: Vec::new(),
        }
    }

    /// Nobody is left, or nobody who may host.
    pub fn is_over(&self) -> bool {
        self.sitting(&self.host).is_none()
    }

    pub fn sitting(&self, person: &str) -> Option<&Sitting> {
        self.people.iter().find(|one| one.person.id == person)
    }

    fn sitting_mut(&mut self, person: &str) -> Option<&mut Sitting> {
        self.people.iter_mut().find(|one| one.person.id == person)
    }

    /// Theirs to answer. A declined one stays, so it can't be sent again and again.
    pub fn asked(&self, person: &str) -> Option<&Asked> {
        let theirs = |asked: &&Asked| asked.person.id == person && !asked.declined;
        self.invites.iter().find(theirs)
    }

    /// Someone who was in it gets their own place back. Anyone else needs an invite.
    pub fn join(&mut self, person: &Person, chair: String) -> Result<(), Why> {
        if let Some(sitting) = self.sitting_mut(&person.id) {
            sitting.away = None;
            sitting.chair = chair;
            return Ok(());
        }
        self.asked(&person.id).ok_or(Why::NotThere)?;
        if self.people.len() >= usize::from(self.made.seats) {
            return Err(Why::Full);
        }
        self.invites.retain(|asked| asked.person.id != person.id);
        let seat = if self.running { None } else { self.free() };
        self.people.push(Sitting {
            person: person.clone(),
            chair,
            seat,
            away: None,
        });
        Ok(())
    }

    /// The same program, on a new line.
    pub fn come_back(&mut self, person: &str) {
        if let Some(sitting) = self.sitting_mut(person) {
            sitting.away = None;
        }
    }

    pub fn invite(&mut self, by: &Person, person: Person, now: i64) -> Result<(), Why> {
        self.sitting(&by.id).ok_or(Why::NotInOne)?;
        let known = self.sitting(&person.id).is_some()
            || self.invites.iter().any(|asked| asked.person == person);
        if known {
            return Ok(());
        }
        if self.invites.len() >= MOST_INVITES {
            return Err(Why::TooMuch);
        }
        self.invites.push(Asked {
            person,
            by: by.clone(),
            since: now,
            declined: false,
        });
        Ok(())
    }

    pub fn decline(&mut self, person: &str) -> Result<(), Why> {
        let theirs = |asked: &&mut Asked| asked.person.id == person && !asked.declined;
        let asked = self.invites.iter_mut().find(theirs);
        asked.ok_or(Why::NotThere)?.declined = true;
        Ok(())
    }

    /// A declined one stays, or it could be sent again and again.
    pub fn take_back(&mut self, by: &str, person: &str) -> Result<(), Why> {
        let asked = self.asked(person).filter(|asked| asked.by.id == by);
        asked.ok_or(Why::NotThere)?;
        self.invites.retain(|asked| asked.person.id != person);
        Ok(())
    }

    pub fn is_host(&self, person: &str, number: u64) -> Result<(), Why> {
        let is = self.host == person && self.number == number;
        is.then_some(()).ok_or(Why::NotHost)
    }

    pub fn seat(&mut self, who: &str, seat: u8) -> Result<(), Why> {
        if seat >= self.made.seats {
            return Err(Why::NotUnderstood);
        }
        let from = self.sitting(who).ok_or(Why::NotThere)?.seat;
        // Only while a match runs has anyone no seat, and then nobody new gets one.
        let from = from.ok_or(Why::Waiting)?;
        for one in &mut self.people {
            if one.person.id == who {
                one.seat = Some(seat);
            } else if one.seat == Some(seat) {
                one.seat = Some(from);
            }
        }
        Ok(())
    }

    pub fn run(&mut self, on: bool) {
        self.running = on;
        if !on {
            while let Some(waiting) = self.people.iter().position(|one| one.seat.is_none()) {
                self.people[waiting].seat = self.free();
            }
        }
    }

    // There always is one: nobody joins a lobby with as many people as seats.
    fn free(&self) -> Option<u8> {
        (0..self.made.seats).find(|seat| self.people.iter().all(|one| one.seat != Some(*seat)))
    }

    /// Their line is gone. They keep their seat for a while.
    pub fn drop(&mut self, person: &str, now: i64) {
        if let Some(sitting) = self.sitting_mut(person) {
            sitting.away.get_or_insert(now);
        }
    }

    /// Out for good, and who they asked can't come any more.
    pub fn leave(&mut self, person: &str) -> Result<(), Why> {
        self.sitting(person).ok_or(Why::NotInOne)?;
        self.people.retain(|one| one.person.id != person);
        self.invites.retain(|asked| asked.by.id != person);
        if self.host == person && self.can_move() {
            let next = self.next_host().or_else(|| {
                // Nobody is here now. Whoever comes back first can still take over.
                let seated = |one: &&Sitting| one.seat.is_some();
                self.people.iter().find(seated)
            });
            if let Some(next) = next.map(|one| one.person.id.clone()) {
                self.host = next;
                self.number += 1;
            }
        }
        Ok(())
    }

    fn can_move(&self) -> bool {
        !self.running || self.made.moves
    }

    fn next_host(&self) -> Option<&Sitting> {
        let can =
            |one: &&Sitting| one.person.id != self.host && one.seat.is_some() && one.away.is_none();
        self.people.iter().find(can)
    }

    /// What waiting long enough does.
    pub fn time_passes(&mut self, now: i64, waits: Waits) {
        self.invites
            .retain(|asked| now - asked.since < waits.invite);
        let seat = match self.running {
            true => i64::from(self.made.waits),
            false => waits.seat,
        };
        let away = |one: &Sitting, long| one.away.is_some_and(|since| now - since >= long);
        let host_is_gone = self
            .sitting(&self.host)
            .is_some_and(|host| away(host, waits.host));
        if host_is_gone
            && self.can_move()
            && let Some(next) = self.next_host().map(|one| one.person.id.clone())
        {
            self.host = next;
            self.number += 1;
        }
        let out: Vec<_> = self.people.iter().filter(|one| away(one, seat)).collect();
        let out: Vec<_> = out.iter().map(|one| one.person.id.clone()).collect();
        for person in out {
            let _ = self.leave(&person);
        }
    }

    /// Who hears something `from` says. Whoever waits for the next match hears nothing
    /// of this one.
    pub fn hears(
        &self,
        from: &str,
        to: &shared::To,
        host: Option<u64>,
    ) -> Result<Vec<String>, Why> {
        let sitting = self.sitting(from).ok_or(Why::NotInOne)?;
        if sitting.seat.is_none() {
            return Err(Why::Waiting);
        }
        if let Some(number) = host {
            self.is_host(from, number)?;
        }
        let meant = |person: &str| match to {
            shared::To::All => true,
            shared::To::Host => person == self.host,
            shared::To::One(one) => person == one,
        };
        let hears = |one: &&Sitting| {
            let id = &one.person.id;
            id != from && one.seat.is_some() && meant(id)
        };
        let hears = self.people.iter().filter(hears);
        Ok(hears.map(|one| one.person.id.clone()).collect())
    }

    /// As one of them sees it.
    pub fn shown(&self, you: &str) -> Shown {
        let invited = self.invites.iter().filter(|asked| asked.by.id == you);
        Shown {
            id: self.id.clone(),
            game: self.made.game.clone(),
            version: self.made.version.clone(),
            seats: self.made.seats,
            running: self.running,
            you: you.to_string(),
            host: Host {
                who: self.host.clone(),
                number: self.number,
            },
            people: self.people.iter().map(member).collect(),
            invited: invited
                .map(|asked| Invited {
                    id: asked.person.id.clone(),
                    name: asked.person.name.clone(),
                    declined: asked.declined,
                })
                .collect(),
        }
    }

    pub fn in_short(&self) -> InLobby {
        InLobby {
            lobby: self.id.clone(),
            game: self.made.game.clone(),
            version: self.made.version.clone(),
            running: self.running,
        }
    }
}

fn member(one: &Sitting) -> Member {
    Member {
        id: one.person.id.clone(),
        name: one.person.name.clone(),
        seat: one.seat,
        here: one.away.is_none(),
    }
}

#[cfg(test)]
mod tests {
    use shared::To;

    use super::*;

    const WAITS: Waits = Waits {
        host: 10,
        seat: 120,
        invite: 3600,
    };

    fn person(id: &str) -> Person {
        Person {
            id: id.to_string(),
            name: id.to_uppercase(),
        }
    }

    fn lobby(seats: u8, moves: bool) -> Lobby {
        let made = Make {
            game: "chess".to_string(),
            version: "1.0.0".to_string(),
            seats,
            waits: 90,
            moves,
        };
        Lobby::new("one".to_string(), made, person("anju"), "a".to_string())
    }

    fn join(lobby: &mut Lobby, who: &str) -> Result<(), Why> {
        lobby.join(&person(who), "b".to_string())
    }

    fn come(lobby: &mut Lobby, who: &str) {
        lobby.invite(&person("anju"), person(who), 0).unwrap();
        join(lobby, who).unwrap();
    }

    fn seats(lobby: &Lobby) -> Vec<(&str, Option<u8>)> {
        let seat = |one: &'_ Sitting| one.seat;
        let people = lobby.people.iter();
        people
            .map(|one| (one.person.id.as_str(), seat(one)))
            .collect()
    }

    #[test]
    fn nobody_comes_in_without_an_invite_or_a_seat() {
        let mut lobby = lobby(2, true);
        assert_eq!(join(&mut lobby, "kafei"), Err(Why::NotThere));
        come(&mut lobby, "kafei");
        lobby.invite(&person("anju"), person("cremia"), 0).unwrap();
        assert_eq!(join(&mut lobby, "cremia"), Err(Why::Full));
        lobby.decline("cremia").unwrap();
        lobby.leave("kafei").unwrap();
        assert_eq!(join(&mut lobby, "cremia"), Err(Why::NotThere));
    }

    #[test]
    fn someone_new_waits_for_the_next_match_and_hears_nothing_of_this_one() {
        let mut lobby = lobby(4, true);
        come(&mut lobby, "kafei");
        lobby.run(true);
        come(&mut lobby, "cremia");
        assert_eq!(seats(&lobby)[2], ("cremia", None));
        assert_eq!(lobby.hears("anju", &To::All, Some(1)).unwrap(), ["kafei"]);
        let one = To::One("cremia".to_string());
        assert!(lobby.hears("anju", &one, None).unwrap().is_empty());
        assert_eq!(lobby.hears("cremia", &To::Host, None), Err(Why::Waiting));
        assert_eq!(lobby.seat("cremia", 0), Err(Why::Waiting));

        lobby.run(false);
        assert_eq!(seats(&lobby)[2], ("cremia", Some(2)));
    }

    #[test]
    fn whoever_dropped_out_gets_their_own_seat_back() {
        let mut lobby = lobby(3, true);
        come(&mut lobby, "kafei");
        lobby.seat("kafei", 2).unwrap();
        lobby.run(true);
        lobby.drop("kafei", 100);
        lobby.time_passes(189, WAITS);
        join(&mut lobby, "kafei").unwrap();
        assert_eq!(seats(&lobby)[1], ("kafei", Some(2)));

        lobby.drop("kafei", 200);
        lobby.time_passes(290, WAITS);
        assert_eq!(seats(&lobby), [("anju", Some(0))]);
        assert_eq!(join(&mut lobby, "kafei"), Err(Why::NotThere));
    }

    #[test]
    fn taking_someones_seat_gives_them_the_one_you_had() {
        let mut lobby = lobby(3, true);
        come(&mut lobby, "kafei");
        lobby.seat("anju", 1).unwrap();
        assert_eq!(seats(&lobby), [("anju", Some(1)), ("kafei", Some(0))]);
        assert_eq!(lobby.seat("anju", 3), Err(Why::NotUnderstood));
    }

    #[test]
    fn another_host_has_a_higher_number_and_the_old_one_is_not_believed() {
        let mut lobby = lobby(3, true);
        come(&mut lobby, "kafei");
        come(&mut lobby, "cremia");
        lobby.run(true);
        lobby.drop("anju", 100);
        lobby.time_passes(109, WAITS);
        assert_eq!(lobby.host, "anju");
        lobby.time_passes(110, WAITS);
        assert_eq!((lobby.host.as_str(), lobby.number), ("kafei", 2));

        join(&mut lobby, "anju").unwrap();
        assert_eq!(lobby.hears("anju", &To::All, Some(1)), Err(Why::NotHost));
        assert_eq!(lobby.hears("kafei", &To::All, Some(1)), Err(Why::NotHost));
        let hears = lobby.hears("kafei", &To::All, Some(2)).unwrap();
        assert_eq!(hears, ["anju", "cremia"]);
    }

    #[test]
    fn a_host_with_secrets_is_waited_for_and_then_it_is_over() {
        let mut lobby = lobby(2, false);
        come(&mut lobby, "kafei");
        lobby.run(true);
        lobby.drop("anju", 100);
        lobby.time_passes(189, WAITS);
        assert_eq!((lobby.host.as_str(), lobby.is_over()), ("anju", false));
        lobby.time_passes(190, WAITS);
        assert!(lobby.is_over());
    }

    #[test]
    fn before_a_match_any_lobby_gets_another_host() {
        let mut lobby = lobby(2, false);
        come(&mut lobby, "kafei");
        lobby.leave("anju").unwrap();
        assert_eq!((lobby.host.as_str(), lobby.number), ("kafei", 2));
        lobby.leave("kafei").unwrap();
        assert!(lobby.is_over());
    }

    #[test]
    fn someone_who_waits_never_hosts_the_match_they_are_not_in() {
        let mut lobby = lobby(3, true);
        lobby.run(true);
        come(&mut lobby, "kafei");
        lobby.leave("anju").unwrap();
        assert!(lobby.is_over());
    }

    #[test]
    fn only_whoever_sent_an_invite_takes_it_back() {
        let mut lobby = lobby(3, true);
        come(&mut lobby, "kafei");
        lobby.invite(&person("anju"), person("cremia"), 0).unwrap();
        assert_eq!(lobby.take_back("kafei", "cremia"), Err(Why::NotThere));
        lobby.take_back("anju", "cremia").unwrap();
        assert_eq!(join(&mut lobby, "cremia"), Err(Why::NotThere));

        lobby.invite(&person("anju"), person("cremia"), 0).unwrap();
        lobby.decline("cremia").unwrap();
        assert_eq!(lobby.take_back("anju", "cremia"), Err(Why::NotThere));
        lobby.invite(&person("anju"), person("cremia"), 0).unwrap();
        assert_eq!(lobby.asked("cremia"), None);
    }

    #[test]
    fn an_invite_runs_out_and_goes_when_whoever_sent_it_goes() {
        let mut lobby = lobby(3, true);
        come(&mut lobby, "kafei");
        lobby.invite(&person("kafei"), person("cremia"), 0).unwrap();
        assert!(lobby.shown("anju").invited.is_empty());
        assert_eq!(lobby.shown("kafei").invited[0].id, "cremia");
        lobby.leave("kafei").unwrap();
        assert_eq!(lobby.asked("cremia"), None);

        lobby.invite(&person("anju"), person("cremia"), 0).unwrap();
        lobby.time_passes(3600, WAITS);
        assert_eq!(lobby.asked("cremia"), None);
    }
}
