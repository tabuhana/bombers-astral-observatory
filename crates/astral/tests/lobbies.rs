//! Lobbies as the `cup`s of the people in them see them.

mod fake;

use std::time::Duration;

use astral::{Astral, Pace, Waits};
use fake::Fake;
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, StatusCode};
use reqwest_websocket::{Message, Upgrade, WebSocket};
use shared::{
    ADMIN, CONNECT, Change, Decide, Device, End, FRIENDS, Friends, FromAstral, Heard, Invite, Kind,
    LARGEST_SAID, Lobby, Make, Play, SPACE, Say, SentInvite, Space, To, ToAstral, Why,
};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

const GAME: &str = "connect-four";
const VERSION: &str = "6.0.0";

fn fast(astral: Astral) -> Astral {
    astral.with_pace(Pace {
        ping_playing: Duration::from_millis(50),
        gone_playing: Duration::from_millis(1000),
        tick: Duration::from_millis(50),
        waits: Waits {
            host: 2,
            seat: 4,
            invite: 60,
        },
        ..Pace::default()
    })
}

struct Someone {
    id: String,
    key: String,
}

impl Someone {
    async fn new(fake: &Fake, name: &str) -> Self {
        let discord = format!("{name}'s Discord");
        let person = fake.store.join(discord, name.to_string()).await.unwrap();
        let id = person.id;
        let key = sign_in(fake, &id).await;
        Self { id, key }
    }

    async fn change(&self, fake: &Fake, change: Change) {
        let asked = Client::new().post(fake.url(FRIENDS)).json(&change);
        let answer = asked.bearer_auth(&self.key).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
    }

    async fn sees(&self, fake: &Fake) -> Friends {
        let asked = Client::new().get(fake.url(FRIENDS)).bearer_auth(&self.key);
        asked.send().await.unwrap().json().await.unwrap()
    }

    async fn befriend(&self, fake: &Fake, other: &Self) {
        let code = other.sees(fake).await.code;
        self.change(fake, Change::Add { code }).await;
        let id = self.id.clone();
        other.change(fake, Change::Accept { id }).await;
    }

    async fn on(&self, fake: &Fake) -> Line {
        Line::open(fake, &self.key).await
    }
}

async fn sign_in(fake: &Fake, person: &str) -> String {
    let device = Device::new("Inn", Kind::Pc);
    let key = fake.store.sign_in(person.to_string(), device);
    key.await.unwrap()
}

/// What a `cup` holds open, with one program on it.
struct Line {
    says: SplitSink<WebSocket, Message>,
    hears: UnboundedReceiver<FromAstral>,
    reads: JoinHandle<()>,
    count: u64,
}

impl Drop for Line {
    fn drop(&mut self) {
        self.reads.abort();
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Place {
    lobby: String,
    chair: String,
    run: String,
    after: u64,
    got: u64,
}

impl Line {
    async fn open(fake: &Fake, key: &str) -> Self {
        let line = Client::new().get(fake.url(CONNECT)).bearer_auth(key);
        let answer = line.upgrade().send().await.unwrap();
        let (says, mut reads) = answer.into_websocket().await.unwrap().split();
        let (tell, hears) = unbounded_channel();
        let reads = tokio::spawn(async move {
            while let Some(Ok(said)) = reads.next().await {
                if let Message::Text(said) = said {
                    let _ = tell.send(serde_json::from_str(&said).unwrap());
                }
            }
        });
        Self {
            says,
            hears,
            reads,
            count: 0,
        }
    }

    async fn send(&mut self, what: ToAstral) {
        let text = serde_json::to_string(&what).unwrap();
        self.says.send(Message::Text(text)).await.unwrap();
    }

    async fn play(&mut self, play: Play) {
        self.send(ToAstral::Play { talk: 1, play }).await;
    }

    async fn say(&mut self, to: To, host: Option<u64>, what: &str) {
        self.count += 1;
        let what = what.to_string();
        let say = Say { to, host, what };
        let count = self.count;
        self.send(ToAstral::Say {
            talk: 1,
            count,
            say,
        })
        .await;
    }

    async fn next(&mut self) -> FromAstral {
        let next = timeout(Duration::from_secs(10), self.hears.recv());
        next.await.expect("nothing came").expect("the line is gone")
    }

    /// Skips what isn't asked about.
    async fn until<T>(&mut self, wanted: impl Fn(&FromAstral) -> Option<T>) -> T {
        loop {
            if let Some(found) = wanted(&self.next().await) {
                return found;
            }
        }
    }

    async fn heard<T>(&mut self, wanted: impl Fn(&Heard) -> Option<T>) -> T {
        self.until(|said| match said {
            FromAstral::Heard { heard, .. } => wanted(heard),
            _ => None,
        })
        .await
    }

    async fn seated(&mut self) -> Place {
        self.until(|said| match said {
            FromAstral::Seated {
                lobby,
                chair,
                run,
                after,
                got,
                ..
            } => Some(Place {
                lobby: lobby.clone(),
                chair: chair.clone(),
                run: run.clone(),
                after: *after,
                got: *got,
            }),
            _ => None,
        })
        .await
    }

    async fn lobby(&mut self, wanted: impl Fn(&Lobby) -> bool) -> Lobby {
        let found = |heard: &Heard| match heard {
            Heard::Lobby(lobby) if wanted(lobby) => Some(lobby.clone()),
            _ => None,
        };
        self.heard(found).await
    }

    async fn said(&mut self) -> String {
        let found = |heard: &Heard| match heard {
            Heard::Said { what, .. } => Some(what.clone()),
            _ => None,
        };
        self.heard(found).await
    }

    async fn no(&mut self) -> Why {
        let found = |heard: &Heard| match heard {
            Heard::No { why, .. } => Some(*why),
            _ => None,
        };
        self.heard(found).await
    }

    async fn gone(&mut self) -> End {
        let found = |heard: &Heard| match heard {
            Heard::Gone { why } => Some(*why),
            _ => None,
        };
        self.heard(found).await
    }

    async fn invites(&mut self) -> Vec<Invite> {
        let found = |heard: &Heard| match heard {
            Heard::Yours { invites, .. } => Some(invites.clone()),
            _ => None,
        };
        self.heard(found).await
    }

    /// The invites they sent, once it looks like this.
    async fn sent(&mut self, like: impl Fn(&[SentInvite]) -> bool) -> Vec<SentInvite> {
        let found = |heard: &Heard| match heard {
            Heard::Yours { sent, .. } if like(sent) => Some(sent.clone()),
            _ => None,
        };
        self.heard(found).await
    }

    async fn makes(&mut self, seats: u8, moves: bool) -> Place {
        self.play(Play::Make(Make {
            game: GAME.to_string(),
            version: VERSION.to_string(),
            seats,
            waits: 4,
            moves,
        }))
        .await;
        self.seated().await
    }

    async fn invites_in(&mut self, friend: &Someone) {
        let friend = friend.id.clone();
        self.play(Play::Invite { friend }).await;
        self.lobby(|lobby| !lobby.invited.is_empty()).await;
    }

    async fn tries(&mut self, lobby: &str) {
        self.play(Play::Join {
            lobby: lobby.to_string(),
            game: GAME.to_string(),
            version: VERSION.to_string(),
        })
        .await;
    }

    async fn joins(&mut self, lobby: &str) -> Place {
        self.tries(lobby).await;
        self.seated().await
    }

    async fn back(&mut self, place: &Place, after: u64) {
        self.send(ToAstral::Back {
            talk: 1,
            lobby: place.lobby.clone(),
            chair: place.chair.clone(),
            run: place.run.clone(),
            after,
        })
        .await;
    }
}

/// Anju hosts, and Kafei is in with them.
struct Two {
    anju: Someone,
    kafei: Someone,
    hosts: Line,
    plays: Line,
    host: Place,
    guest: Place,
}

async fn two(fake: &Fake, seats: u8, moves: bool) -> Two {
    let anju = Someone::new(fake, "Anju").await;
    let kafei = Someone::new(fake, "Kafei").await;
    anju.befriend(fake, &kafei).await;
    let (mut hosts, mut plays) = (anju.on(fake).await, kafei.on(fake).await);
    let host = hosts.makes(seats, moves).await;
    hosts.invites_in(&kafei).await;
    let guest = plays.joins(&host.lobby).await;
    hosts.lobby(|lobby| lobby.people.len() == 2).await;
    plays.lobby(|lobby| lobby.people.len() == 2).await;
    Two {
        anju,
        kafei,
        hosts,
        plays,
        host,
        guest,
    }
}

#[tokio::test]
async fn only_an_invite_from_a_friend_lets_anyone_in() {
    let fake = Fake::start_with(fast).await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    let mut hosts = anju.on(&fake).await;
    let mut other = kafei.on(&fake).await;
    let place = hosts.makes(2, true).await;
    let friend = kafei.id.clone();
    hosts.play(Play::Invite { friend }).await;
    assert_eq!(hosts.no().await, Why::NotFriends);

    // Not theirs and not there look the same.
    for lobby in [place.lobby.as_str(), "nowhere"] {
        other.tries(lobby).await;
        assert_eq!(other.no().await, Why::NotThere);
    }

    anju.befriend(&fake, &kafei).await;
    other.play(Play::Watch).await;
    assert!(other.invites().await.is_empty());
    hosts.invites_in(&kafei).await;
    let invites = other.invites().await;
    assert_eq!(invites[0].lobby, place.lobby);
    assert_eq!(
        (invites[0].name.as_str(), invites[0].game.as_str()),
        ("Anju", GAME)
    );

    let id = kafei.id.clone();
    anju.change(&fake, Change::Remove { id }).await;
    assert!(other.invites().await.is_empty());
    other.tries(&place.lobby).await;
    assert_eq!(other.no().await, Why::NotThere);

    anju.befriend(&fake, &kafei).await;
    other
        .play(Play::Join {
            lobby: place.lobby.clone(),
            game: GAME.to_string(),
            version: "5.0.0".to_string(),
        })
        .await;
    assert_eq!(other.no().await, Why::OtherVersion);
    let lobby = place.lobby.clone();
    other.play(Play::Decline { lobby }).await;
    let lobby = hosts.lobby(|lobby| lobby.invited[0].declined).await;
    assert_eq!(lobby.people.len(), 1);
    other.tries(&place.lobby).await;
    assert_eq!(other.no().await, Why::NotThere);
}

#[tokio::test]
async fn an_invite_is_seen_by_both_and_can_be_taken_back() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 4, true).await;
    let cremia = Someone::new(&fake, "Cremia").await;
    two.anju.befriend(&fake, &cremia).await;
    // As Bombers does it: a program that only watches, in no lobby itself.
    let (mut watches, mut asked) = (two.anju.on(&fake).await, cremia.on(&fake).await);
    watches.play(Play::Watch).await;
    asked.play(Play::Watch).await;
    assert!(watches.sent(|_| true).await.is_empty());
    assert!(asked.invites().await.is_empty());

    two.hosts.invites_in(&cremia).await;
    let sent = watches.sent(|sent| !sent.is_empty()).await;
    let invite = asked.invites().await.remove(0);
    assert_eq!(
        (sent[0].to.as_str(), sent[0].name.as_str()),
        (cremia.id.as_str(), "Cremia")
    );
    assert_eq!(Some(sent[0].until), invite.until);
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
    assert!((now + 1..=now + 60).contains(&sent[0].until));

    let take_back = Play::TakeBack {
        lobby: invite.lobby.clone(),
        friend: cremia.id.clone(),
    };
    // Kafei is in there too, but it isn't theirs.
    two.plays.play(take_back.clone()).await;
    assert_eq!(two.plays.no().await, Why::NotThere);
    watches.play(take_back.clone()).await;
    assert!(asked.invites().await.is_empty());
    watches.sent(|sent| sent.is_empty()).await;
    asked.tries(&invite.lobby).await;
    assert_eq!(asked.no().await, Why::NotThere);

    let friend = cremia.id.clone();
    two.hosts.play(Play::Invite { friend }).await;
    assert_eq!(asked.invites().await.len(), 1);
    let lobby = invite.lobby;
    asked.play(Play::Decline { lobby }).await;
    watches
        .sent(|sent| sent.first().is_some_and(|one| one.declined))
        .await;
    watches.play(take_back).await;
    assert_eq!(watches.no().await, Why::NotThere);
}

#[tokio::test]
async fn an_invite_says_who_in_there_you_blocked() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 4, true).await;
    let cremia = Someone::new(&fake, "Cremia").await;
    for friend in [&two.anju, &two.kafei] {
        friend.befriend(&fake, &cremia).await;
    }
    let id = two.kafei.id.clone();
    cremia.change(&fake, Change::Block { id }).await;
    let mut line = cremia.on(&fake).await;
    line.play(Play::Watch).await;
    assert!(line.invites().await.is_empty());
    two.hosts.invites_in(&cremia).await;
    assert_eq!(line.invites().await[0].blocked, ["Kafei"]);
}

#[tokio::test]
async fn what_is_said_comes_once_and_in_order_across_a_dropped_line() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 2, true).await;
    two.hosts.say(To::All, Some(1), "one").await;
    let n = two
        .plays
        .until(|said| match said {
            FromAstral::Heard { n, .. } => *n,
            _ => None,
        })
        .await;

    drop(two.plays);
    let away = |lobby: &Lobby| !lobby.people[1].here;
    let lobby = two.hosts.lobby(away).await;
    assert_eq!(
        lobby.people[1].seat,
        Some(1),
        "a dropped line cost the seat"
    );
    two.hosts.say(To::All, Some(1), "two").await;
    let kafei = To::One(two.kafei.id.clone());
    two.hosts.say(kafei, Some(1), "three").await;
    // The same one again, as a `cup` does that isn't sure it arrived.
    two.hosts.count -= 1;
    two.hosts.say(To::All, Some(1), "three").await;
    two.hosts.say(To::All, Some(1), "four").await;

    let mut plays = two.kafei.on(&fake).await;
    plays.back(&two.guest, n).await;
    let place = plays.seated().await;
    assert_eq!((place.after, &place.chair), (n, &two.guest.chair));
    for expected in ["two", "three", "four"] {
        assert_eq!(plays.said().await, expected);
    }
    two.hosts.lobby(|lobby| lobby.people[1].here).await;

    plays.say(To::Host, None, "move").await;
    assert_eq!(two.hosts.said().await, "move");
    let long = "a".repeat(LARGEST_SAID + 1);
    plays.say(To::Host, None, &long).await;
    assert_eq!(plays.no().await, Why::TooMuch);
}

#[tokio::test]
async fn whoever_missed_too_much_is_told_so() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 2, true).await;
    drop(two.plays);
    two.hosts.lobby(|lobby| !lobby.people[1].here).await;
    for _ in 0..600 {
        two.hosts.say(To::All, None, "move").await;
    }
    let all = |said: &FromAstral| match said {
        FromAstral::Got { count: 600, .. } => Some(()),
        _ => None,
    };
    two.hosts.until(all).await;

    let mut plays = two.kafei.on(&fake).await;
    plays.back(&two.guest, 0).await;
    assert_eq!(plays.seated().await.after, 600);
    let first = plays.heard(|heard| Some(heard.clone())).await;
    assert_eq!(first, Heard::Behind);
    two.hosts.say(To::All, None, "all of it").await;
    assert_eq!(plays.said().await, "all of it");
}

#[tokio::test]
async fn while_a_match_runs_someone_new_only_waits() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 3, true).await;
    let cremia = Someone::new(&fake, "Cremia").await;
    two.anju.befriend(&fake, &cremia).await;
    two.plays.play(Play::Running { host: 1, on: true }).await;
    assert_eq!(two.plays.no().await, Why::NotHost);
    two.hosts.play(Play::Running { host: 1, on: true }).await;
    two.hosts.invites_in(&cremia).await;

    let mut waits = cremia.on(&fake).await;
    waits.joins(&two.host.lobby).await;
    let lobby = waits.lobby(|_| true).await;
    assert!(lobby.running && lobby.people[2].seat.is_none());
    two.hosts.say(To::All, Some(1), "secret").await;
    let place = Say {
        to: To::All,
        host: None,
        what: "here".to_string(),
    };
    two.hosts.play(Play::Place(place)).await;
    assert_eq!(two.plays.said().await, "secret");
    let there = |heard: &Heard| matches!(heard, Heard::Place { .. }).then_some(());
    two.plays.heard(there).await;

    two.hosts.play(Play::Running { host: 1, on: false }).await;
    let next = waits.next().await;
    let FromAstral::Heard { heard, .. } = next else {
        panic!("{next:?}");
    };
    let Heard::Lobby(lobby) = heard else {
        panic!("heard of the match: {heard:?}");
    };
    assert_eq!(lobby.people[2].seat, Some(2));
}

#[tokio::test]
async fn another_host_takes_the_match_and_the_old_one_comes_back_as_a_player() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 2, true).await;
    two.hosts.play(Play::Running { host: 1, on: true }).await;
    for version in [2, 1] {
        two.hosts
            .play(Play::Keep {
                host: 1,
                version,
                block: format!("match {version}"),
            })
            .await;
    }
    two.hosts.say(To::All, Some(1), "kept").await;
    two.plays.said().await;
    drop(two.hosts);

    let kafei = two.kafei.id.clone();
    let lobby = two.plays.lobby(|lobby| lobby.host.who == kafei).await;
    assert_eq!((lobby.host.number, lobby.running), (2, true));
    let kept = |heard: &Heard| match heard {
        Heard::Kept { version, block, .. } => Some((*version, block.clone())),
        _ => None,
    };
    let kept = two.plays.heard(kept).await;
    assert_eq!(kept, (2, "match 2".to_string()));

    let mut old = two.anju.on(&fake).await;
    old.back(&two.host, 0).await;
    let place = old.seated().await;
    old.count = place.got;
    let lobby = old.lobby(|_| true).await;
    assert_eq!((lobby.host.number, lobby.people[0].seat), (2, Some(0)));
    old.say(To::All, Some(1), "mine").await;
    assert_eq!(old.no().await, Why::NotHost);
    old.say(To::Host, None, "a move").await;
    assert_eq!(two.plays.said().await, "a move");
}

#[tokio::test]
async fn a_match_with_secrets_waits_for_its_host_and_then_ends() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 2, false).await;
    two.hosts.play(Play::Running { host: 1, on: true }).await;
    two.plays.lobby(|lobby| lobby.running).await;
    drop(two.hosts);
    let lobby = two.plays.lobby(|lobby| !lobby.people[0].here).await;
    assert_eq!(lobby.host.who, two.anju.id);
    assert_eq!(two.plays.gone().await, End::Over);
    two.plays.makes(2, true).await;
}

#[tokio::test]
async fn a_match_counts_as_its_hosts_space() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 2, true).await;
    let code = two.kafei.sees(&fake).await.code;
    fake.store.make_owner(&code).await.unwrap().unwrap();
    let limit = Client::new().post(fake.url(ADMIN));
    let limit = limit.json(&Decide::Limit { bytes: 10 });
    let limit = limit.bearer_auth(&two.kafei.key).send().await.unwrap();
    assert_eq!(limit.status(), StatusCode::OK);
    let keep = |version, long| Play::Keep {
        host: 1,
        version,
        block: "x".repeat(long),
    };

    two.hosts.play(keep(1, 10)).await;
    let saved = async {
        loop {
            let space = Client::new().get(fake.url(SPACE));
            let space = space.bearer_auth(&two.anju.key).send().await.unwrap();
            let space: Space = space.json().await.unwrap();
            if let Some(kept) = space.things.first() {
                return (kept.what.clone(), space.used);
            }
            sleep(Duration::from_millis(20)).await;
        }
    };
    let saved = timeout(Duration::from_secs(10), saved).await.unwrap();
    assert_eq!(saved, ("saved matches".to_string(), 10));

    two.hosts.play(keep(2, 11)).await;
    assert_eq!(two.hosts.no().await, Why::NoRoom);
    two.hosts.play(keep(3, 9)).await;
    two.hosts.say(To::All, Some(1), "goes on").await;
    assert_eq!(two.plays.said().await, "goes on");
}

#[tokio::test]
async fn a_lobby_and_its_match_are_there_after_astral_starts_again() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 2, false).await;
    two.hosts.play(Play::Running { host: 1, on: true }).await;
    let keep = Play::Keep {
        host: 1,
        version: 7,
        block: "match".to_string(),
    };
    two.hosts.play(keep).await;
    two.hosts.say(To::All, Some(1), "before").await;
    two.plays.said().await;
    sleep(Duration::from_millis(500)).await;
    let fake = fake.stop().start_with(fast).await;

    let mut hosts = two.anju.on(&fake).await;
    hosts.back(&two.host, 0).await;
    let place = hosts.seated().await;
    assert_ne!(place.run, two.host.run);
    assert_eq!(place.got, 0);
    let first = hosts.heard(|heard| Some(heard.clone())).await;
    assert_eq!(first, Heard::Behind);
    let lobby = hosts.lobby(|_| true).await;
    assert!(lobby.running && !lobby.people[1].here);
    let kept = |heard: &Heard| match heard {
        Heard::Kept { version, .. } => Some(*version),
        _ => None,
    };
    assert_eq!(hosts.heard(kept).await, 7);

    let mut plays = two.kafei.on(&fake).await;
    plays.back(&two.guest, 1).await;
    plays.lobby(|lobby| lobby.people[0].here).await;
    hosts.say(To::All, Some(1), "after").await;
    assert_eq!(plays.said().await, "after");
}

#[tokio::test]
async fn coming_in_from_another_computer_takes_your_own_place() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 2, true).await;
    let key = sign_in(&fake, &two.kafei.id).await;
    let mut laptop = Line::open(&fake, &key).await;
    laptop.joins(&two.host.lobby).await;
    assert_eq!(two.plays.gone().await, End::Elsewhere);
    let lobby = laptop.lobby(|_| true).await;
    assert_eq!((lobby.people.len(), lobby.people[1].seat), (2, Some(1)));

    // The first computer's line comes back, and doesn't take the place from the laptop.
    let mut desktop = two.kafei.on(&fake).await;
    desktop.back(&two.guest, 0).await;
    assert_eq!(desktop.gone().await, End::Elsewhere);
    drop(two.plays);
    two.hosts.say(To::All, None, "hello").await;
    assert_eq!(laptop.said().await, "hello");
}

#[tokio::test]
async fn after_astral_starts_again_a_place_is_still_only_its_own_programs() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 2, true).await;
    let key = sign_in(&fake, &two.kafei.id).await;
    let mut laptop = Line::open(&fake, &key).await;
    let place = laptop.joins(&two.host.lobby).await;
    two.hosts.say(To::All, None, "hello").await;
    laptop.said().await;
    let fake = fake.stop().start_with(fast).await;

    // The computer they left is back first, and still has no place.
    let mut desktop = two.kafei.on(&fake).await;
    desktop.back(&two.guest, 0).await;
    assert_eq!(desktop.gone().await, End::Elsewhere);

    // The line drops again before the laptop hears it's back, so it asks the same again.
    for _ in 0..2 {
        let mut laptop = Line::open(&fake, &key).await;
        laptop.back(&place, 1).await;
        let again = laptop.seated().await;
        assert_eq!((&again.chair, again.got), (&place.chair, 0));
        assert_ne!(again.run, place.run);
        let first = laptop.heard(|heard| Some(heard.clone())).await;
        assert_eq!(first, Heard::Behind);
    }
}

#[tokio::test]
async fn leaving_is_for_good_and_a_seat_nobody_comes_back_to_is_free_again() {
    let fake = Fake::start_with(fast).await;
    let mut two = two(&fake, 2, true).await;
    two.plays.play(Play::Leave { lobby: None }).await;
    assert_eq!(two.plays.gone().await, End::Left);
    two.hosts.lobby(|lobby| lobby.people.len() == 1).await;
    two.plays.tries(&two.host.lobby).await;
    assert_eq!(two.plays.no().await, Why::NotThere);

    two.hosts.invites_in(&two.kafei).await;
    two.plays.joins(&two.host.lobby).await;
    two.hosts.lobby(|lobby| lobby.people.len() == 2).await;
    drop(two.plays);
    two.hosts.lobby(|lobby| lobby.people.len() == 1).await;
}
