//! Calls as the `cup`s of the people in them see them.

mod fake;

use std::collections::VecDeque;
use std::time::Duration;

use astral::{Astral, CallWaits, Pace};
use fake::Fake;
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use reqwest_websocket::{Message as Line, Upgrade, WebSocket};
use shared::{
    CONNECT, Call, CallEnd, CallHeard, CallNow, CallSeat, CallWhy, Called, Change, Chat, Device,
    Do, FRIENDS, Friends, FromAstral, Kind, LARGEST_PASSED, Message, STATUS, Status, ToAstral,
    Told,
};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::JoinHandle;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(10);
const TALK: u32 = 1;

fn paced(astral: Astral, calls: CallWaits) -> Astral {
    astral.with_pace(Pace {
        ping_playing: Duration::from_millis(50),
        gone_playing: Duration::from_secs(2),
        tick: Duration::from_millis(50),
        calls,
        ..Pace::default()
    })
}

/// Nothing runs out while a test looks at something else.
fn slow(astral: Astral) -> Astral {
    paced(astral, CallWaits { ring: 60, back: 60 })
}

fn short_rings(astral: Astral) -> Astral {
    paced(astral, CallWaits { ring: 2, back: 60 })
}

fn short_breaks(astral: Astral) -> Astral {
    paced(astral, CallWaits { ring: 60, back: 2 })
}

struct Someone {
    id: String,
    key: String,
}

impl Someone {
    async fn new(fake: &Fake, name: &str) -> Self {
        let discord = format!("{name}'s Discord");
        let person = fake.store.join(discord, name.to_string()).await.unwrap();
        let device = Device::new("Inn", Kind::Pc);
        let id = person.id;
        let key = fake.store.sign_in(id.clone(), device).await.unwrap();
        Self { id, key }
    }

    async fn changes(&self, fake: &Fake, change: Change) {
        let asked = Client::new().post(fake.url(FRIENDS)).json(&change);
        let answer = asked.bearer_auth(&self.key).send().await.unwrap();
        assert!(answer.status().is_success());
    }

    async fn shows(&self, fake: &Fake, status: Status) {
        let asked = Client::new().post(fake.url(STATUS)).json(&status);
        let answer = asked.bearer_auth(&self.key).send().await.unwrap();
        assert!(answer.status().is_success());
    }

    async fn befriends(&self, fake: &Fake, other: &Self) {
        let asked = Client::new().get(fake.url(FRIENDS)).bearer_auth(&other.key);
        let friends: Friends = asked.send().await.unwrap().json().await.unwrap();
        self.changes(fake, Change::Add { code: friends.code }).await;
        let id = self.id.clone();
        other.changes(fake, Change::Accept { id }).await;
    }

    /// One of their computers, with a program that hears of calls and one that shows chats.
    async fn at(&self, fake: &Fake) -> Phone {
        let mut phone = Phone::connect(fake, &self.key).await;
        phone.says(&ToAstral::Friends).await;
        phone.listens(None).await;
        phone.now(|_| true).await;
        phone
    }
}

struct Phone {
    says: SplitSink<WebSocket, Line>,
    hears: UnboundedReceiver<FromAstral>,
    reads: JoinHandle<()>,
    seat: Option<CallSeat>,
    /// What came in their chats and nobody looked at yet.
    lines: VecDeque<Message>,
    chats: VecDeque<Chat>,
    /// How many are new to them in the chat of the last line that was looked at.
    missed: u32,
}

impl Drop for Phone {
    fn drop(&mut self) {
        self.reads.abort();
    }
}

impl Phone {
    async fn connect(fake: &Fake, key: &str) -> Self {
        let line = Client::new().get(fake.url(CONNECT)).bearer_auth(key);
        let answer = line.upgrade().send().await.unwrap();
        let (says, mut reads) = answer.into_websocket().await.unwrap().split();
        let (tell, hears) = unbounded_channel();
        let reads = tokio::spawn(async move {
            while let Some(Ok(said)) = reads.next().await {
                if let Line::Text(said) = said {
                    let _ = tell.send(serde_json::from_str(&said).unwrap());
                }
            }
        });
        Self {
            says,
            hears,
            reads,
            seat: None,
            lines: VecDeque::new(),
            chats: VecDeque::new(),
            missed: 0,
        }
    }

    async fn says(&mut self, what: &ToAstral) {
        let what = serde_json::to_string(what).unwrap();
        self.says.send(Line::Text(what)).await.unwrap();
    }

    async fn listens(&mut self, seat: Option<CallSeat>) {
        self.says(&ToAstral::Calls { talk: TALK, seat }).await;
    }

    async fn asks(&mut self, call: Call) {
        self.says(&ToAstral::Call { talk: TALK, call }).await;
    }

    async fn rings(&mut self, friend: &Someone) {
        let friend = friend.id.clone();
        let video = false;
        self.asks(Call::Ring { friend, video }).await;
    }

    async fn asks_in(&mut self, friend: &Someone) {
        let friend = friend.id.clone();
        self.asks(Call::AskIn { friend }).await;
    }

    async fn picks_up(&mut self, call: &str) {
        let call = call.to_string();
        self.asks(Call::PickUp { call }).await;
    }

    async fn passes(&mut self, to: &Someone, came: u64, words: &str) {
        let (to, words) = (to.id.clone(), words.to_string());
        self.asks(Call::Pass { to, came, words }).await;
    }

    /// The next that is like this.
    async fn hears<T>(&mut self, like: impl Fn(&FromAstral) -> Option<T>) -> T {
        let mut others = Vec::new();
        let hear = async {
            loop {
                let said = self.hears.recv().await.expect("the line is gone");
                match &said {
                    FromAstral::InCall { seat, .. } => self.seat = Some(seat.clone()),
                    FromAstral::Message { message, .. } => self.lines.push_back(message.clone()),
                    FromAstral::Chat { chat } => self.chats.push_back(chat.clone()),
                    _ => {}
                }
                if let Some(found) = like(&said) {
                    return found;
                }
                others.push(serde_json::to_string(&said).unwrap());
            }
        };
        let heard = timeout(WAIT, hear).await;
        heard.unwrap_or_else(|_| panic!("only heard {others:#?}"))
    }

    async fn now(&mut self, like: impl Fn(&CallNow) -> bool) -> CallNow {
        self.hears(|said| match heard(said) {
            Some(CallHeard::Now(now)) if like(now) => Some(now.clone()),
            _ => None,
        })
        .await
    }

    /// The call that rings here.
    async fn rung(&mut self) -> String {
        let now = self.now(|now| !now.rings.is_empty()).await;
        now.rings[0].call.clone()
    }

    async fn quiet(&mut self) {
        self.now(|now| now.rings.is_empty()).await;
    }

    /// Once so many are in it. Gives each `came`, in the order they came.
    async fn with(&mut self, many: usize) -> Vec<u64> {
        let all = |now: &CallNow| now.call.as_ref().map_or(0, |call| call.people.len()) == many;
        let call = self.now(all).await.call.unwrap();
        call.people.iter().map(|one| one.came).collect()
    }

    async fn over(&mut self, wanted: CallEnd) {
        self.ends(wanted).await;
        self.now(|now| now.call.is_none()).await;
    }

    async fn ends(&mut self, wanted: CallEnd) {
        let why = self.hears(|said| match heard(said) {
            Some(CallHeard::Over { why, .. }) => Some(*why),
            _ => None,
        });
        assert_eq!(why.await, wanted);
    }

    async fn cannot(&mut self, word: &str, wanted: CallWhy) {
        let no = self.hears(|said| match heard(said) {
            Some(CallHeard::No { to, why }) => Some((to.clone(), *why)),
            _ => None,
        });
        assert_eq!(no.await, (word.to_string(), wanted));
    }

    async fn passed(&mut self) -> (String, u64, String) {
        self.hears(|said| match heard(said) {
            Some(CallHeard::Passed { from, came, words }) => {
                Some((from.clone(), *came, words.clone()))
            }
            _ => None,
        })
        .await
    }

    /// The next line in a chat. How the chat is now always comes after it.
    async fn line(&mut self) -> Message {
        while self.lines.is_empty() || self.chats.is_empty() {
            self.hears(|said| matches!(said, FromAstral::Chat { .. }).then_some(()))
                .await;
        }
        self.missed = self.chats.pop_front().unwrap().new;
        self.lines.pop_front().unwrap()
    }

    async fn does(&mut self, what: Do) -> Told {
        self.says(&ToAstral::Do { ask: 1, what }).await;
        self.hears(|said| match said {
            FromAstral::Told { told, .. } => Some(told.clone()),
            _ => None,
        })
        .await
    }
}

fn heard(said: &FromAstral) -> Option<&CallHeard> {
    match said {
        FromAstral::Call { heard, .. } => Some(heard),
        _ => None,
    }
}

async fn two(fake: &Fake) -> (Someone, Someone) {
    let anju = Someone::new(fake, "Anju").await;
    let kafei = Someone::new(fake, "Kafei").await;
    anju.befriends(fake, &kafei).await;
    (anju, kafei)
}

/// Both in one call, that she began.
async fn talking(fake: &Fake, anju: &Someone, kafei: &Someone) -> (Phone, Phone) {
    let (mut hers, mut his) = (anju.at(fake).await, kafei.at(fake).await);
    hers.rings(kafei).await;
    let call = his.rung().await;
    his.picks_up(&call).await;
    his.with(2).await;
    hers.with(2).await;
    (hers, his)
}

#[tokio::test]
async fn it_rings_everywhere_and_is_picked_up_once() {
    let fake = Fake::start_with(slow).await;
    let (anju, kafei) = two(&fake).await;
    let (mut hers, mut his) = (anju.at(&fake).await, kafei.at(&fake).await);
    let mut his_other = kafei.at(&fake).await;
    // Hidden is up to him.
    kafei.shows(&fake, Status::Offline).await;

    let (friend, video) = (kafei.id.clone(), true);
    hers.asks(Call::Ring { friend, video }).await;
    let mine = hers.now(|now| now.call.is_some()).await.call.unwrap();
    assert_eq!((mine.you.as_str(), mine.since), (anju.id.as_str(), None));
    assert!(mine.video && mine.people[0].here && mine.asked[0].id == kafei.id);
    let ring = his.now(|now| !now.rings.is_empty()).await.rings.remove(0);
    assert_eq!(
        (ring.from.as_str(), ring.name.as_str()),
        (anju.id.as_str(), "Anju")
    );
    assert!(ring.video && ring.people.is_empty() && ring.until == mine.asked[0].until);
    assert_eq!(his_other.rung().await, ring.call);

    his.picks_up(&ring.call).await;
    let came = his.with(2).await;
    assert_eq!(hers.with(2).await, came);
    assert!(came[1] > came[0]);
    let other = his_other.now(|now| now.rings.is_empty()).await;
    assert!(other.elsewhere && other.call.is_none());
    his_other.picks_up(&ring.call).await;
    his_other.cannot("pick-up", CallWhy::NotThere).await;
    his_other.asks(Call::Leave).await;
    his_other.cannot("leave", CallWhy::NotInOne).await;

    // What their pages have to say to each other, and only to who is there now.
    his.passes(&anju, came[0] - 1, "for before").await;
    his.passes(&anju, came[0], "offer").await;
    assert_eq!(
        hers.passed().await,
        (kafei.id.clone(), came[1], "offer".into())
    );
    hers.passes(&kafei, came[1], "answer").await;
    assert_eq!(
        his.passed().await,
        (anju.id.clone(), came[0], "answer".into())
    );
    let long = "x".repeat(LARGEST_PASSED + 1);
    hers.passes(&kafei, came[1], &long).await;
    hers.cannot("pass", CallWhy::TooMuch).await;

    his.asks(Call::Leave).await;
    his.over(CallEnd::Left).await;
    hers.over(CallEnd::Done).await;
    let line = his_other.line().await;
    assert_eq!(
        (line.by.as_str(), line.words.as_deref()),
        (anju.id.as_str(), Some(""))
    );
    let call = line.call.unwrap();
    assert!(call.video && call.lasted.is_some_and(|lasted| lasted < 10));
    assert_eq!(his_other.missed, 0, "he was in it");
}

#[tokio::test]
async fn not_there_and_saying_no_look_the_same() {
    let fake = Fake::start_with(short_rings).await;
    let (anju, kafei) = two(&fake).await;
    let mut hers = anju.at(&fake).await;
    let missed = |message: &Message| {
        let video = false;
        let refused = false;
        let lasted = None;
        message.call
            == Some(Called {
                video,
                refused,
                lasted,
            })
    };

    // He isn't there, and finds it later.
    hers.rings(&kafei).await;
    let gone = hers.now(|now| now.call.is_some()).await.call.unwrap();
    hers.over(CallEnd::Nobody).await;
    assert!(missed(&hers.line().await));
    let mut his = Phone::connect(&fake, &kafei.key).await;
    his.says(&ToAstral::Friends).await;
    let chats = his.hears(|said| match said {
        FromAstral::Chats { chats, .. } => Some(chats.clone()),
        _ => None,
    });
    let chat = chats.await.remove(0);
    assert!(chat.new == 1 && missed(&chat.last.unwrap()));

    // He says no.
    his.listens(None).await;
    hers.rings(&kafei).await;
    let rings = hers.now(|now| now.call.is_some()).await.call.unwrap();
    let call = his.rung().await;
    his.asks(Call::No { call }).await;
    his.quiet().await;
    // Everything she hears until it's over is what she heard before.
    let mut heard = Vec::new();
    loop {
        let said = hers.hears(heard_of_calls).await;
        let over = matches!(said, CallHeard::Over { .. });
        heard.push(said);
        if over {
            break;
        }
    }
    let why = CallEnd::Nobody;
    let call = rings.call.clone();
    assert_eq!(heard, [CallHeard::Over { call, why }]);
    let shape = |call: &shared::InCall| (call.asked.len(), call.people.len(), call.since);
    assert_eq!(shape(&gone), shape(&rings));
    let line = hers.line().await;
    assert!(missed(&line));
    assert!(his.line().await.call.unwrap().refused);
    assert_eq!(his.missed, 1, "only the first one is news");
    // Nor does she hear it with something he does later.
    let (friend, at) = (anju.id.clone(), line.at);
    let (emoji, on) = ("👍".to_string(), true);
    let react = Do::React {
        friend,
        at,
        emoji,
        on,
    };
    assert!(his.does(react).await == Told::Done);
    assert!(his.line().await.call.unwrap().refused);
    let line = hers.line().await;
    assert!(missed(&line) && line.reactions.len() == 1);

    let friend = kafei.id.clone();
    let (at, words) = (line.at, "never happened".to_string());
    let told = hers.does(Do::Edit { friend, at, words }).await;
    assert!(matches!(told, Told::No { .. }));
    let friend = kafei.id.clone();
    assert!(hers.does(Do::Delete { friend, at }).await == Told::Done);
    let deleted = his.line().await;
    assert!(deleted.at == at && deleted.words.is_none() && deleted.call.is_none());
}

fn heard_of_calls(said: &FromAstral) -> Option<CallHeard> {
    heard(said).cloned()
}

#[tokio::test]
async fn two_who_call_each_other_are_in_one_call() {
    let fake = Fake::start_with(slow).await;
    let (anju, kafei) = two(&fake).await;
    let (mut hers, mut his) = (anju.at(&fake).await, kafei.at(&fake).await);
    tokio::join!(hers.rings(&kafei), his.rings(&anju));
    hers.with(2).await;
    his.with(2).await;
    his.rings(&anju).await;
    his.cannot("ring", CallWhy::InOne).await;
    hers.asks(Call::Leave).await;
    his.over(CallEnd::Done).await;

    // Also after a no, while it still goes on for her.
    hers.over(CallEnd::Left).await;
    hers.rings(&kafei).await;
    let call = his.rung().await;
    his.asks(Call::No { call }).await;
    his.quiet().await;
    his.rings(&anju).await;
    his.with(2).await;
    hers.with(2).await;
}

#[tokio::test]
async fn friends_are_asked_in_when_everyone_knows_them() {
    let fake = Fake::start_with(slow).await;
    let (anju, kafei) = two(&fake).await;
    let cremia = Someone::new(&fake, "Cremia").await;
    let (mut hers, mut his) = talking(&fake, &anju, &kafei).await;
    hers.asks_in(&cremia).await;
    hers.cannot("ask-in", CallWhy::NotFriends).await;
    anju.befriends(&fake, &cremia).await;
    hers.asks_in(&cremia).await;
    hers.cannot("ask-in", CallWhy::NotAllFriends).await;
    cremia.befriends(&fake, &kafei).await;
    let mut cremias = cremia.at(&fake).await;
    hers.asks_in(&cremia).await;
    let asked = |now: &CallNow| now.call.as_ref().is_some_and(|call| !call.asked.is_empty());
    his.now(asked).await;
    his.asks_in(&cremia).await;
    his.cannot("ask-in", CallWhy::ThereAlready).await;

    let ring = cremias
        .now(|now| !now.rings.is_empty())
        .await
        .rings
        .remove(0);
    assert_eq!(ring.from, anju.id);
    assert_eq!(ring.people[0].id, kafei.id);
    // It ends between two of them while it rings.
    let id = kafei.id.clone();
    cremia.changes(&fake, Change::Remove { id }).await;
    cremias.picks_up(&ring.call).await;
    cremias.cannot("pick-up", CallWhy::Cannot).await;

    cremia.befriends(&fake, &kafei).await;
    let gorman = Someone::new(&fake, "Gorman").await;
    let romani = Someone::new(&fake, "Romani").await;
    for one in [&gorman, &romani] {
        anju.befriends(&fake, one).await;
        kafei.befriends(&fake, one).await;
    }
    // Cremia still counts, as nobody is told that she can't.
    hers.asks_in(&gorman).await;
    hers.asks_in(&romani).await;
    hers.cannot("ask-in", CallWhy::Full).await;

    // Gorman calls Romani, who changes over to the one that rings.
    let (mut gormans, mut romanis) = (gorman.at(&fake).await, romani.at(&fake).await);
    gorman.befriends(&fake, &romani).await;
    romanis.rings(&gorman).await;
    let now = gormans.now(|now| now.rings.len() == 2).await;
    let from_her = now.rings.iter().find(|ring| ring.from == romani.id);
    gormans.picks_up(&from_her.unwrap().call).await;
    romanis.with(2).await;
    gormans.picks_up(&ring.call).await;
    romanis.over(CallEnd::Done).await;
    gormans.ends(CallEnd::Left).await;
    gormans.with(3).await;
    assert_eq!(his.with(3).await.len(), 3);
    hers.with(3).await;

    // Whoever began it can go.
    hers.asks(Call::Leave).await;
    his.with(2).await;
    gormans.asks(Call::Leave).await;
    his.over(CallEnd::Done).await;
}

#[tokio::test]
async fn a_line_that_drops_is_waited_for() {
    let fake = Fake::start_with(short_breaks).await;
    let (anju, kafei) = two(&fake).await;
    let (mut hers, his) = talking(&fake, &anju, &kafei).await;
    let seat = his.seat.clone();
    drop(his);
    let away = |now: &CallNow| now.call.as_ref().is_some_and(|call| !call.people[1].here);
    let before = hers.now(away).await.call.unwrap().people[1].came;

    let mut his = Phone::connect(&fake, &kafei.key).await;
    his.listens(seat.clone()).await;
    let came = his.with(2).await;
    assert!(came[1] > before);
    assert_eq!(hers.with(2).await, came);
    hers.passes(&kafei, before, "from before").await;
    hers.passes(&kafei, came[1], "again").await;
    assert_eq!(his.passed().await.2, "again");

    // Not in time.
    drop(his);
    hers.now(away).await;
    hers.over(CallEnd::Done).await;
    let mut his = Phone::connect(&fake, &kafei.key).await;
    his.listens(seat).await;
    his.over(CallEnd::Gone).await;

    // He hung up before the line was back.
    let (mut hers, his) = talking(&fake, &anju, &kafei).await;
    let seat = his.seat.clone().unwrap();
    let mut again = Phone::connect(&fake, &kafei.key).await;
    again.says(&ToAstral::LeaveCall { seat }).await;
    hers.over(CallEnd::Done).await;
}

#[tokio::test]
async fn a_call_is_still_there_after_astral_starts_again() {
    let fake = Fake::start_with(slow).await;
    let (anju, kafei) = two(&fake).await;
    let (hers, his) = talking(&fake, &anju, &kafei).await;
    let (her_seat, his_seat) = (hers.seat.clone(), his.seat.clone());
    drop((hers, his));
    let fake = fake.stop().start_with(short_breaks).await;

    let mut his = Phone::connect(&fake, &kafei.key).await;
    his.says(&ToAstral::Friends).await;
    his.listens(his_seat).await;
    his.with(2).await;
    let mut hers = Phone::connect(&fake, &anju.key).await;
    hers.listens(her_seat).await;
    hers.with(2).await;
    let both = |now: &CallNow| now.call.as_ref().is_some_and(|call| call.people[1].here);
    his.now(both).await;
    drop(hers);
    his.over(CallEnd::Done).await;
    assert!(his.line().await.call.unwrap().lasted.is_some());
}

#[tokio::test]
async fn it_ends_with_the_friendship_and_with_the_program() {
    let fake = Fake::start_with(slow).await;
    let (anju, kafei) = two(&fake).await;
    let (mut hers, mut his) = talking(&fake, &anju, &kafei).await;
    let id = kafei.id.clone();
    anju.changes(&fake, Change::Block { id }).await;
    his.over(CallEnd::Done).await;
    hers.over(CallEnd::Left).await;
    his.rings(&anju).await;
    his.cannot("ring", CallWhy::NotFriends).await;

    let id = kafei.id.clone();
    anju.changes(&fake, Change::Unblock { id }).await;
    anju.befriends(&fake, &kafei).await;
    his.rings(&anju).await;
    let call = hers.rung().await;
    hers.picks_up(&call).await;
    hers.with(2).await;
    his.says(&ToAstral::CallsClosed { talk: TALK }).await;
    hers.over(CallEnd::Done).await;

    // Nobody can ring on and on.
    for _ in 0..8 {
        hers.rings(&kafei).await;
        hers.now(|now| now.call.is_some()).await;
        hers.asks(Call::Leave).await;
        hers.over(CallEnd::Left).await;
    }
    for _ in 0..3 {
        hers.rings(&kafei).await;
        hers.asks(Call::Leave).await;
    }
    let no = hers.hears(|said| match heard(said) {
        Some(CallHeard::No { why, .. }) if *why == CallWhy::TooMuch => Some(()),
        _ => None,
    });
    no.await;
}
