//! Every lobby there is, and what the programs on people's computers ask of them.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use shared::{
    End, Heard, InLobby, Invite, LARGEST_KEPT, LARGEST_PLACE, LARGEST_SAID, Make, Play, Say,
    SentInvite, ToAstral, Why,
};
use tokio::sync::{Mutex as Turns, OnceCell, OwnedMutexGuard};
use ulid::Ulid;

use crate::app::Astral;
use crate::lobby::{Asked, Lobby, Waits};
use crate::lobby_file::Match;
use crate::room::{Had, Hearer, Out, Room};
use crate::store::{Person, Store, now};

const MOST_TALKS: usize = 16;
const MOST_LOBBIES: usize = 20;

type Rooms = HashMap<String, Arc<Turns<Room>>>;
type Turn = OwnedMutexGuard<Room>;

pub struct Lobbies {
    store: Store,
    waits: Waits,
    /// Another one every time Astral starts.
    run: String,
    rooms: OnceCell<Mutex<Rooms>>,
    watching: Mutex<HashMap<String, Vec<Hearer>>>,
    // So an older `Heard::Yours` never comes after a newer one.
    telling: Turns<()>,
}

/// The line of one `cup`, and the programs that talk over it.
pub struct Line {
    person: Person,
    out: Arc<Out>,
    talks: HashMap<u32, Talk>,
}

#[derive(Default)]
struct Talk {
    watching: bool,
    seat: Option<Seat>,
}

struct Seat {
    lobby: String,
    chair: String,
}

/// Why something didn't happen.
pub enum No {
    Why(Why),
    Broke(anyhow::Error),
}

impl From<Why> for No {
    fn from(why: Why) -> Self {
        Self::Why(why)
    }
}

impl From<anyhow::Error> for No {
    fn from(error: anyhow::Error) -> Self {
        Self::Broke(error)
    }
}

impl Line {
    pub fn new(person: Person, out: Arc<Out>) -> Self {
        let talks = HashMap::new();
        Self { person, out, talks }
    }

    /// Whether a dropped line has to be noticed soon.
    pub fn plays(&self) -> bool {
        self.talks.values().any(|talk| talk.seat.is_some())
    }

    fn hearer(&self, talk: u32) -> Hearer {
        let out = self.out.clone();
        Hearer { talk, out }
    }

    fn talk(&mut self, talk: u32) -> Result<&mut Talk, Why> {
        if self.talks.len() >= MOST_TALKS && !self.talks.contains_key(&talk) {
            return Err(Why::TooMuch);
        }
        Ok(self.talks.entry(talk).or_default())
    }
}

impl Lobbies {
    pub fn new(store: Store, waits: Waits) -> Self {
        Self {
            store,
            waits,
            run: Ulid::generate().to_string(),
            rooms: OnceCell::new(),
            watching: Mutex::default(),
            telling: Turns::default(),
        }
    }

    pub async fn hear(&self, line: &mut Line, said: ToAstral) -> anyhow::Result<()> {
        match said {
            ToAstral::Play { talk, play } => {
                let asked = play.clone();
                match self.play(line, talk, play).await {
                    Err(No::Why(why)) => line.hearer(talk).no(&asked, why),
                    Err(No::Broke(error)) => return Err(error),
                    Ok(()) => {}
                }
            }
            ToAstral::Say { talk, count, say } => self.say(line, talk, count, say).await?,
            ToAstral::Back {
                talk,
                lobby,
                chair,
                run,
                after,
            } => {
                let had = Had { chair, run, after };
                self.back(line, talk, lobby, had).await?;
            }
            ToAstral::Closed { talk } => self.close(line, talk).await?,
            // The line itself sees to these.
            ToAstral::Friends
            | ToAstral::Do { .. }
            | ToAstral::LookUp { .. }
            | ToAstral::Straight { .. }
            | ToAstral::Calls { .. }
            | ToAstral::Call { .. }
            | ToAstral::LeaveCall { .. }
            | ToAstral::CallsClosed { .. }
            | ToAstral::Idle { .. } => {}
        }
        Ok(())
    }

    /// The line is gone, and every program on it.
    pub async fn hang_up(&self, mut line: Line) -> anyhow::Result<()> {
        let talks: Vec<u32> = line.talks.keys().copied().collect();
        for talk in talks {
            self.close(&mut line, talk).await?;
        }
        Ok(())
    }

    async fn close(&self, line: &mut Line, talk: u32) -> anyhow::Result<()> {
        let Some(had) = line.talks.remove(&talk) else {
            return Ok(());
        };
        if had.watching {
            let mut watching = self.watching();
            if let Some(hearers) = watching.get_mut(&line.person.id) {
                hearers.retain(|one| one.talk != talk || !Arc::ptr_eq(&one.out, &line.out));
                if hearers.is_empty() {
                    watching.remove(&line.person.id);
                }
            }
        }
        let Some(seat) = had.seat else {
            return Ok(());
        };
        let Some(mut room) = self.room(&seat.lobby).await? else {
            return Ok(());
        };
        if room.drop_line(&line.person.id, &line.hearer(talk)) {
            let mut next = room.lobby.clone();
            next.drop(&line.person.id, now()?);
            self.settle(&mut room, next, None).await?;
            room.show();
        }
        Ok(())
    }

    async fn play(&self, line: &mut Line, talk: u32, play: Play) -> Result<(), No> {
        match play {
            Play::Watch => self.watch(line, talk).await,
            Play::Make(make) => self.make(line, talk, make).await,
            Play::Join {
                lobby,
                game,
                version,
            } => self.join(line, talk, &lobby, (game, version)).await,
            Play::Decline { lobby } => {
                let room = self.room(&lobby).await?.ok_or(Why::NotThere)?;
                self.change(room, |lobby| lobby.decline(&line.person.id))
                    .await
            }
            Play::Invite { friend } => {
                let room = self.seated(line, talk).await?;
                let friend = self.store.friend(line.person.id.clone(), friend).await?;
                let friend = friend.ok_or(Why::NotFriends)?;
                let now = now()?;
                self.change(room, |lobby| lobby.invite(&line.person, friend, now))
                    .await
            }
            Play::TakeBack { lobby, friend } => {
                let room = self.room(&lobby).await?.ok_or(Why::NotThere)?;
                self.change(room, |lobby| lobby.take_back(&line.person.id, &friend))
                    .await
            }
            Play::Seat { host, who, seat } => {
                let room = self.seated(line, talk).await?;
                self.change(room, |lobby| {
                    lobby.is_host(&line.person.id, host)?;
                    lobby.seat(&who, seat)
                })
                .await
            }
            Play::Running { host, on } => {
                let room = self.seated(line, talk).await?;
                self.change(room, |lobby| {
                    lobby.is_host(&line.person.id, host)?;
                    lobby.run(on);
                    Ok(())
                })
                .await
            }
            // `cup` counts these and sends them apart.
            Play::Say(_) => Err(Why::NotUnderstood.into()),
            Play::Place(place) => {
                if place.what.len() > LARGEST_PLACE {
                    return Err(Why::TooMuch.into());
                }
                let room = self.seated(line, talk).await?;
                Ok(room.place(&line.person.id, place)?)
            }
            Play::Keep {
                host,
                version,
                block,
            } => {
                if block.len() > LARGEST_KEPT || i64::try_from(version).is_err() {
                    return Err(Why::TooMuch.into());
                }
                let mut room = self.seated(line, talk).await?;
                let me = line.person.id.clone();
                room.lobby.is_host(&me, host)?;
                let (lobby, size) = (room.lobby.id.clone(), block.len() as u64);
                if !self.store.fits_match(me, lobby, size).await? {
                    return Err(Why::NoRoom.into());
                }
                let newer = Match {
                    number: host,
                    version,
                    block,
                };
                Ok(room.keep(&line.person.id, newer)?)
            }
            Play::Leave { lobby } => self.leave(line, talk, lobby).await,
        }
    }

    async fn watch(&self, line: &mut Line, talk: u32) -> Result<(), No> {
        let hearer = line.hearer(talk);
        let person = line.person.id.clone();
        let already = std::mem::replace(&mut line.talk(talk)?.watching, true);
        if !already {
            let mut watching = self.watching();
            watching.entry(person.clone()).or_default().push(hearer);
        }
        Ok(self.yours(&person).await?)
    }

    async fn make(&self, line: &mut Line, talk: u32, make: Make) -> Result<(), No> {
        if !make.makes_sense() {
            return Err(Why::NotUnderstood.into());
        }
        self.nowhere_yet(line, talk).await?;
        if self.of(&line.person.id).await?.lobbies.len() >= MOST_LOBBIES {
            return Err(Why::TooMuch.into());
        }
        let id = Ulid::generate().to_string();
        let lobby = Lobby::new(id.clone(), make, line.person.clone(), new_chair());
        self.store.save_lobby(lobby.clone(), None).await?;
        let room = Arc::new(Turns::new(Room::new(lobby, None)));
        let mut turn = room.clone().lock_owned().await;
        self.rooms().await?.insert(id, room);
        self.sit(line, talk, &mut turn)?;
        drop(turn);
        Ok(self.yours(&line.person.id).await?)
    }

    async fn join(
        &self,
        line: &mut Line,
        talk: u32,
        lobby: &str,
        plays: (String, String),
    ) -> Result<(), No> {
        self.nowhere_yet(line, talk).await?;
        let mut room = self.room(lobby).await?.ok_or(Why::NotThere)?;
        let me = &line.person;
        if room.lobby.sitting(&me.id).is_none() {
            let asked = room.lobby.asked(&me.id).ok_or(Why::NotThere)?;
            let friend = self.store.friend(me.id.clone(), asked.by.id.clone());
            friend.await?.ok_or(Why::NotThere)?;
        }
        let made = &room.lobby.made;
        if (&made.game, &made.version) != (&plays.0, &plays.1) {
            return Err(Why::OtherVersion.into());
        }
        let mut next = room.lobby.clone();
        next.join(me, new_chair())?;
        let told = self.settle(&mut room, next, None).await?;
        self.sit(line, talk, &mut room)?;
        drop(room);
        self.all_of_theirs(told).await
    }

    fn sit(&self, line: &mut Line, talk: u32, room: &mut Room) -> Result<(), Why> {
        let hearer = line.hearer(talk);
        let person = line.person.id.clone();
        let sitting = room.lobby.sitting(&person).ok_or(Why::NotInOne)?;
        line.talk(talk)?.seat = Some(Seat {
            lobby: room.lobby.id.clone(),
            chair: sitting.chair.clone(),
        });
        room.sit(&person, &self.run, hearer);
        room.show();
        Ok(())
    }

    /// The program was here before its line dropped, and nothing has to be asked again.
    async fn back(
        &self,
        line: &mut Line,
        talk: u32,
        lobby: String,
        had: Had,
    ) -> anyhow::Result<()> {
        let hearer = line.hearer(talk);
        let gone = |why| hearer.tell(Heard::Gone { why });
        let person = line.person.clone();
        let Ok(program) = line.talk(talk) else {
            gone(End::Over);
            return Ok(());
        };
        let room = self.room(&lobby).await?;
        let Some(mut room) = room.filter(|room| room.lobby.sitting(&person.id).is_some()) else {
            gone(End::Over);
            return Ok(());
        };
        let chair = had.chair.clone();
        if !room.sit_again(&person.id, &self.run, hearer.clone(), had) {
            gone(End::Elsewhere);
            return Ok(());
        }
        program.seat = Some(Seat { lobby, chair });
        let mut next = room.lobby.clone();
        next.come_back(&person.id);
        self.settle(&mut room, next, None).await?;
        room.show();
        Ok(())
    }

    async fn say(&self, line: &mut Line, talk: u32, count: u64, say: Say) -> anyhow::Result<()> {
        let hearer = line.hearer(talk);
        let asked = Play::Say(Say {
            what: String::new(),
            ..say.clone()
        });
        let mut room = match self.seated(line, talk).await {
            Ok(room) => room,
            Err(No::Why(why)) => {
                hearer.no(&asked, why);
                return Ok(());
            }
            Err(No::Broke(error)) => return Err(error),
        };
        let person = &line.person.id;
        if !room.is_new(person, count) {
            return Ok(());
        }
        let said = match say.what.len() > LARGEST_SAID {
            true => Err(Why::TooMuch),
            false => room.say(person, say),
        };
        if let Err(why) = said {
            hearer.no(&asked, why);
        }
        Ok(())
    }

    async fn leave(&self, line: &mut Line, talk: u32, lobby: Option<String>) -> Result<(), No> {
        let mut room = match lobby {
            Some(lobby) => self.room(&lobby).await?.ok_or(Why::NotThere)?,
            None => self.seated(line, talk).await?,
        };
        let me = line.person.id.clone();
        let mut next = room.lobby.clone();
        next.leave(&me)?;
        let told = self.settle(&mut room, next, Some(&me)).await?;
        for talk in line.talks.values_mut() {
            talk.seat.take_if(|seat| seat.lobby == room.lobby.id);
        }
        room.show();
        drop(room);
        self.all_of_theirs(told).await
    }

    async fn change(
        &self,
        mut room: Turn,
        work: impl FnOnce(&mut Lobby) -> Result<(), Why>,
    ) -> Result<(), No> {
        let mut next = room.lobby.clone();
        work(&mut next)?;
        let told = self.settle(&mut room, next, None).await?;
        room.show();
        drop(room);
        self.all_of_theirs(told).await
    }

    /// Saved first, so nobody hears of something that starting again would take back.
    /// Gives whoever's own list this changes.
    async fn settle(
        &self,
        room: &mut Room,
        next: Lobby,
        left: Option<&str>,
    ) -> anyhow::Result<BTreeSet<String>> {
        if next == room.lobby {
            return Ok(BTreeSet::new());
        }
        if next.is_over() {
            self.store.forget_lobby(next.id.clone()).await?;
            self.rooms().await?.remove(&next.id);
            room.over = true;
        } else {
            let newer = room.kept.clone().filter(|_| room.unsaved);
            self.store.save_lobby(next.clone(), newer).await?;
            room.unsaved = false;
        }
        let before = std::mem::replace(&mut room.lobby, next);
        room.clear(left);
        let same = !room.over && listed(&before) == listed(&room.lobby);
        let everyone = [&before, &room.lobby].into_iter().flat_map(|lobby| {
            let people = lobby.people.iter().map(|one| &one.person.id);
            people.chain(lobby.invites.iter().map(|asked| &asked.person.id))
        });
        Ok(everyone.filter(|_| !same).cloned().collect())
    }

    async fn all_of_theirs(&self, people: BTreeSet<String>) -> Result<(), No> {
        for person in people {
            self.yours(&person).await?;
        }
        Ok(())
    }

    /// Tells whoever is watching for them what they're asked to, what they're in, and whom they asked.
    pub async fn yours(&self, person: &str) -> anyhow::Result<()> {
        let _turn = self.telling.lock().await;
        let hearers = self.watching().get(person).cloned().unwrap_or_default();
        if hearers.is_empty() {
            return Ok(());
        }
        let of = self.of(person).await?;
        let mut sent = Vec::new();
        for (asked, lobby) in of.sent {
            let friend = self.store.friend(person.to_string(), asked.person.id);
            let Some(friend) = friend.await? else {
                continue;
            };
            sent.push(SentInvite {
                lobby: lobby.lobby,
                game: lobby.game,
                version: lobby.version,
                to: friend.id,
                name: friend.name,
                until: asked.since + self.waits.invite,
                declined: asked.declined,
            });
        }
        let mut invites = Vec::new();
        for (asked, lobby, people) in of.asked {
            let friend = self.store.friend(person.to_string(), asked.by.id);
            // Whoever isn't a friend any more can't ask them anything.
            let Some(friend) = friend.await? else {
                continue;
            };
            let blocked = self.store.blocked_among(person.to_string(), people);
            invites.push(Invite {
                lobby: lobby.lobby,
                game: lobby.game,
                version: lobby.version,
                from: friend.id,
                name: friend.name,
                blocked: blocked.await?.into_iter().map(|one| one.name).collect(),
                until: Some(asked.since + self.waits.invite),
            });
        }
        for hearer in hearers {
            hearer.tell(Heard::Yours {
                invites: invites.clone(),
                lobbies: of.lobbies.clone(),
                sent: sent.clone(),
            });
        }
        Ok(())
    }

    async fn of(&self, person: &str) -> anyhow::Result<Theirs> {
        let mut rooms: Vec<_> = self.rooms().await?.clone().into_iter().collect();
        rooms.sort_by(|(one, _), (other, _)| one.cmp(other));
        let mut of = Theirs::default();
        for (_, room) in rooms {
            let room = room.lock().await;
            let lobby = &room.lobby;
            if room.over {
                continue;
            }
            if lobby.sitting(person).is_some() {
                of.lobbies.push(lobby.in_short());
                let sent = lobby.invites.iter().filter(|asked| asked.by.id == person);
                of.sent
                    .extend(sent.map(|asked| (asked.clone(), lobby.in_short())));
            } else if let Some(theirs) = lobby.asked(person) {
                let people = lobby.people.iter().map(|one| one.person.clone());
                of.asked
                    .push((theirs.clone(), lobby.in_short(), people.collect()));
            }
        }
        Ok(of)
    }

    /// One step of the clock, for every lobby whatever happens to another.
    async fn time_passes(&self) -> anyhow::Result<()> {
        let rooms: Vec<_> = self.rooms().await?.keys().cloned().collect();
        let mut went = Ok(());
        for room in rooms {
            went = self.time_passes_in(&room).await.and(went);
        }
        went
    }

    /// Seats and invites run out, hosts change, and the match goes to disk.
    async fn time_passes_in(&self, lobby: &str) -> anyhow::Result<()> {
        let Some(mut room) = self.room(lobby).await? else {
            return Ok(());
        };
        let mut next = room.lobby.clone();
        next.time_passes(now()?, self.waits);
        if next != room.lobby {
            let told = self.settle(&mut room, next, None).await?;
            room.show();
            drop(room);
            for person in told {
                self.yours(&person).await?;
            }
        } else if room.unsaved
            && let Some(kept) = room.kept.clone()
        {
            self.store.save_match(lobby.to_string(), kept).await?;
            room.unsaved = false;
        }
        Ok(())
    }

    async fn nowhere_yet(&self, line: &Line, talk: u32) -> Result<(), No> {
        match self.seated(line, talk).await {
            Ok(_) => Err(Why::AlreadyInOne.into()),
            Err(No::Why(_)) => Ok(()),
            Err(broke) => Err(broke),
        }
    }

    /// The lobby this program is in.
    async fn seated(&self, line: &Line, talk: u32) -> Result<Turn, No> {
        let seat = line.talks.get(&talk).and_then(|talk| talk.seat.as_ref());
        let seat = seat.ok_or(Why::NotInOne)?;
        let room = self.room(&seat.lobby).await?;
        let room = room.filter(|room| room.has(&line.person.id, &seat.chair));
        Ok(room.ok_or(Why::NotInOne)?)
    }

    async fn room(&self, lobby: &str) -> anyhow::Result<Option<Turn>> {
        let room = self.rooms().await?.get(lobby).cloned();
        let Some(room) = room else {
            return Ok(None);
        };
        Ok(Some(room.lock_owned().await).filter(|room| !room.over))
    }

    // Read from disk the first time anyone needs them.
    async fn rooms(&self) -> anyhow::Result<MutexGuard<'_, Rooms>> {
        let read = async || {
            let lobbies = self.store.lobbies().await?.into_iter();
            let rooms = lobbies.map(|(lobby, kept)| {
                let id = lobby.id.clone();
                (id, Arc::new(Turns::new(Room::new(lobby, kept))))
            });
            anyhow::Ok(Mutex::new(rooms.collect()))
        };
        let rooms = self.rooms.get_or_try_init(read).await?;
        Ok(rooms.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn watching(&self) -> MutexGuard<'_, HashMap<String, Vec<Hearer>>> {
        self.watching.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn new_chair() -> String {
    Ulid::generate().to_string()
}

/// What one person has to do with lobbies.
#[derive(Default)]
struct Theirs {
    asked: Vec<Open>,
    sent: Vec<(Asked, InLobby)>,
    lobbies: Vec<InLobby>,
}

/// An invite, the lobby it's to, and who is in there.
type Open = (Asked, InLobby, Vec<Person>);

/// What people's own lists show of a lobby.
fn listed(lobby: &Lobby) -> (InLobby, Vec<&str>, Vec<(&str, bool)>) {
    let people = lobby.people.iter().map(|one| one.person.id.as_str());
    let invites = lobby.invites.iter();
    let invites = invites.map(|asked| (asked.person.id.as_str(), asked.declined));
    (lobby.in_short(), people.collect(), invites.collect())
}

/// Keeps the clock of every lobby, for as long as Astral runs.
pub async fn keep_lobbies(astral: Arc<Astral>) {
    loop {
        if let Err(error) = astral.lobbies.time_passes().await {
            eprintln!("lobbies: {error:#}");
        }
        tokio::time::sleep(astral.pace.tick.max(Duration::from_millis(10))).await;
    }
}
