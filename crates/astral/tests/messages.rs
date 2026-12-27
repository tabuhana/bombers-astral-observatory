//! What friends write to each other, as their computers hear it.

mod fake;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use astral::{Pace, Wanted, hand_over};
use fake::buckets::DOT;
use fake::{Fake, reach, seal};
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, Response, StatusCode};
use reqwest_websocket::{Message as Line, Upgrade, WebSocket};
use shared::{
    CONNECT, Change, Chat, Device, Do, FRIENDS, Friends, FromAstral, Kind, LARGEST_FILE, LookUp,
    MESSAGE_FILES, MESSAGE_PICTURES, MOST_EMOJI, MOST_PINS, Message, Near, Page, SPACE, STATUS,
    Space, Status, ToAstral, Told, Uploaded, With,
};
use tokio::time::{sleep, timeout};

const WAIT: Duration = Duration::from_secs(10);

/// Someone at one of their computers, with everything it has heard.
struct Someone {
    id: String,
    key: String,
    line: WebSocket,
    asks: u32,
    heard: Vec<FromAstral>,
}

impl Someone {
    async fn new(fake: &Fake, name: &str) -> Self {
        let discord = format!("{name}'s Discord");
        let person = fake.store.join(discord, name.to_string()).await.unwrap();
        Self::at(fake, person.id).await
    }

    async fn at(fake: &Fake, id: String) -> Self {
        let device = Device::new("Inn", Kind::Pc);
        let key = fake.store.sign_in(id.clone(), device).await.unwrap();
        let line = Client::new().get(fake.url(CONNECT)).bearer_auth(&key);
        let answer = line.upgrade().send().await.unwrap();
        let mut someone = Self {
            id,
            key,
            line: answer.into_websocket().await.unwrap(),
            asks: 0,
            heard: Vec::new(),
        };
        someone.says(&ToAstral::Friends).await;
        someone.hears(|said| chats(said).map(drop)).await;
        someone
    }

    async fn says(&mut self, what: &ToAstral) {
        let what = serde_json::to_string(what).unwrap();
        self.line.send(Line::Text(what)).await.unwrap();
    }

    /// The next that is like this. What came before it stays in `heard`.
    async fn hears<T>(&mut self, like: impl Fn(&FromAstral) -> Option<T>) -> T {
        let hear = async {
            loop {
                if let Line::Text(said) = self.line.next().await.unwrap().unwrap() {
                    let said = serde_json::from_str(&said).unwrap();
                    let found = like(&said);
                    self.heard.push(said);
                    if let Some(found) = found {
                        return found;
                    }
                }
            }
        };
        timeout(WAIT, hear).await.expect("heard nothing like it")
    }

    async fn asks(&mut self, what: impl FnOnce(u32) -> ToAstral) -> Told {
        self.asks += 1;
        let number = self.asks;
        self.says(&what(number)).await;
        self.hears(|said| match said {
            FromAstral::Told { ask, told } if *ask == number => Some(told.clone()),
            _ => None,
        })
        .await
    }

    async fn does(&mut self, what: Do) -> Told {
        self.asks(|ask| ToAstral::Do { ask, what }).await
    }

    async fn done(&mut self, what: Do) {
        assert!(self.does(what).await == Told::Done);
    }

    /// Why not.
    async fn cannot(&mut self, what: Do) -> String {
        match self.does(what).await {
            Told::No { why } => why,
            _ => panic!("it went"),
        }
    }

    /// Returns what it's called.
    async fn writes(&mut self, to: &str, words: &str) -> u64 {
        let mark = format!("{}-{}", self.id, self.asks);
        self.heard.clear();
        self.done(write(to, &mark, words)).await;
        self.message().at
    }

    async fn looks(&mut self, what: LookUp) -> Told {
        self.asks(|ask| ToAstral::LookUp { ask, what }).await
    }

    async fn page(&mut self, friend: &str, near: Near, many: usize) -> Page {
        let friend = friend.to_string();
        match self.looks(LookUp::Page { friend, near, many }).await {
            Told::Page(page) => page,
            _ => panic!("no page"),
        }
    }

    async fn finds(&mut self, words: &str) -> Vec<String> {
        let look = LookUp::Search {
            words: words.to_string(),
            friend: None,
            before: None,
        };
        let Told::Matches { matches } = self.looks(look).await else {
            panic!("nothing was looked for");
        };
        let words = matches.into_iter().map(|one| one.message.words.unwrap());
        words.collect()
    }

    async fn uploads(&self, fake: &Fake, file: &'static [u8]) -> Uploaded {
        let picture = Client::new().put(fake.url(MESSAGE_PICTURES)).body(file);
        let answer = picture.bearer_auth(&self.key).send().await.unwrap();
        answer.json().await.unwrap()
    }

    /// Uploads one and sends it.
    async fn shares(&mut self, fake: &Fake, to: &str, mark: &str, words: &str) -> Message {
        let Uploaded::Done { version } = self.uploads(fake, DOT).await else {
            panic!("it wasn't taken");
        };
        self.heard.clear();
        self.done(with(write(to, mark, words), &version)).await;
        self.message()
    }

    async fn gives(&self, fake: &Fake, file: Vec<u8>) -> Response {
        let file = Client::new().put(fake.url(MESSAGE_FILES)).body(file);
        file.bearer_auth(&self.key).send().await.unwrap()
    }

    async fn sees(&self, fake: &Fake, friend: &str, version: &str) -> Response {
        let picture = fake.url(&format!("{MESSAGE_FILES}/{friend}/{version}"));
        let picture = Client::new().get(picture).bearer_auth(&self.key);
        picture.send().await.unwrap()
    }

    async fn uses(&self, fake: &Fake) -> u64 {
        let space = Client::new().get(fake.url(SPACE)).bearer_auth(&self.key);
        let space: Space = space.send().await.unwrap().json().await.unwrap();
        space.used
    }

    /// The last message it heard.
    fn message(&self) -> Message {
        let messages = self.heard.iter().rev().find_map(message);
        messages.expect("no message")
    }

    async fn chat(&mut self) -> Chat {
        self.hears(chat).await
    }

    /// Everything that was on its way is here after this.
    async fn settles(&mut self) {
        let nobody = "nobody".to_string();
        self.looks(LookUp::Pins { friend: nobody }).await;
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

    async fn code(&self, fake: &Fake) -> String {
        let asked = Client::new().get(fake.url(FRIENDS)).bearer_auth(&self.key);
        let friends: Friends = asked.send().await.unwrap().json().await.unwrap();
        friends.code
    }
}

fn with(mut write: Do, version: &str) -> Do {
    if let Do::Write { with, .. } = &mut write {
        *with = Some(With {
            version: version.to_string(),
            name: "..\\a \u{202e}mask.exe".to_string(),
        });
    }
    write
}

fn message(said: &FromAstral) -> Option<Message> {
    match said {
        FromAstral::Message { message, .. } => Some(message.clone()),
        _ => None,
    }
}

fn chat(said: &FromAstral) -> Option<Chat> {
    match said {
        FromAstral::Chat { chat } => Some(chat.clone()),
        _ => None,
    }
}

fn chats(said: &FromAstral) -> Option<Vec<Chat>> {
    match said {
        FromAstral::Chats { chats, .. } => Some(chats.clone()),
        _ => None,
    }
}

fn write(to: &str, mark: &str, words: &str) -> Do {
    Do::Write {
        friend: to.to_string(),
        mark: mark.to_string(),
        words: words.to_string(),
        reply: None,
        file: None,
        with: None,
    }
}

fn words(page: &Page) -> Vec<&str> {
    let words = page.messages.iter();
    words
        .map(|message| message.words.as_deref().unwrap_or("deleted"))
        .collect()
}

async fn befriend(fake: &Fake, one: &mut Someone, other: &mut Someone) {
    let code = other.code(fake).await;
    one.changes(fake, Change::Add { code }).await;
    let id = one.id.clone();
    other.changes(fake, Change::Accept { id }).await;
    // Both hear of their chats again.
    one.hears(|said| chats(said).map(drop)).await;
    other.hears(|said| chats(said).map(drop)).await;
}

async fn two_friends(fake: &Fake) -> (Someone, Someone) {
    let mut anju = Someone::new(fake, "Anju").await;
    let mut kafei = Someone::new(fake, "Kafei").await;
    befriend(fake, &mut anju, &mut kafei).await;
    (anju, kafei)
}

#[tokio::test]
async fn a_message_reaches_every_computer_of_both_and_counts_until_it_is_read() {
    let fake = Fake::start().await;
    let (mut anju, mut kafei) = two_friends(&fake).await;
    let mut laptop = Someone::at(&fake, kafei.id.clone()).await;

    let first = anju.writes(&kafei.id, "  dinner?\n").await;
    let second = anju.writes(&kafei.id, "at the inn").await;
    assert!(second > first);
    for computer in [&mut kafei, &mut laptop] {
        let message = computer.hears(message).await;
        assert_eq!(message.words.as_deref(), Some("dinner?"));
        assert_eq!((message.at, &message.by), (first, &anju.id));
        assert_eq!(computer.chat().await.new, 1);
        assert_eq!(computer.chat().await.new, 2);
    }

    let (friend, at) = (anju.id.clone(), first);
    anju.heard.clear();
    laptop.done(Do::Read { friend, at }).await;
    let here = kafei.chat().await;
    assert_eq!((here.new, here.read), (1, Some(first)));
    assert_eq!(here.last.unwrap().words.as_deref(), Some("at the inn"));
    assert_eq!(anju.chat().await.seen, Some(first));

    kafei.writes(&anju.id, "yes").await;
    let here = anju.chat().await;
    assert_eq!((here.new, here.seen.unwrap() > second), (1, true));
}

#[tokio::test]
async fn sending_twice_gives_one_and_nobody_writes_a_stranger() {
    let fake = Fake::start().await;
    let (mut anju, kafei) = two_friends(&fake).await;
    let sakon = Someone::new(&fake, "Sakon").await;

    for _ in 0..3 {
        anju.done(write(&kafei.id, "one", "dinner?")).await;
    }
    let page = anju.page(&kafei.id, Near::Newest, 50).await;
    assert_eq!(words(&page), ["dinner?"]);

    let stranger = anju.cannot(write(&sakon.id, "two", "hey")).await;
    let nobody = anju.cannot(write("nobody", "three", "hey")).await;
    assert_eq!(stranger, nobody);
    let myself = anju.id.clone();
    assert_eq!(anju.cannot(write(&myself, "four", "hey")).await, nobody);
    let friend = sakon.id.clone();
    assert!(matches!(
        anju.looks(LookUp::Pins { friend }).await,
        Told::No { .. }
    ));

    let empty = anju.cannot(write(&kafei.id, "five", " \n ")).await;
    assert_eq!(empty, "There's nothing in it.");
    let long = anju
        .cannot(write(&kafei.id, "six", &"é".repeat(4001)))
        .await;
    assert!(long.contains("4001"), "{long}");
    anju.done(write(&kafei.id, "six", &"é".repeat(4000))).await;
}

#[tokio::test]
async fn changing_deleting_answering_reacting_and_pinning() {
    let fake = Fake::start().await;
    let (mut anju, mut kafei) = two_friends(&fake).await;
    let (hers, his) = (anju.id.clone(), kafei.id.clone());
    let at = anju.writes(&his, "dinner").await;

    let edit = |friend: &str, words: &str| Do::Edit {
        friend: friend.to_string(),
        at,
        words: words.to_string(),
    };
    anju.done(edit(&his, "dinner?")).await;
    assert!(anju.message().edited);
    kafei.cannot(edit(&hers, "no dinner")).await;

    let answer = Do::Write {
        friend: hers.clone(),
        mark: "answer".to_string(),
        words: "yes!".to_string(),
        reply: Some(at),
        file: None,
        with: None,
    };
    kafei.done(answer).await;
    let reply = kafei.message().reply.unwrap();
    assert_eq!((reply.at, reply.by.as_str()), (at, hers.as_str()));
    assert_eq!(reply.words.as_deref(), Some("dinner?"));

    let react = |friend: &str, emoji: &str, on| Do::React {
        friend: friend.to_string(),
        at,
        emoji: emoji.to_string(),
        on,
    };
    kafei.done(react(&hers, "🎂", true)).await;
    kafei.done(react(&hers, "🎂", true)).await;
    anju.done(react(&his, "🎂", true)).await;
    let reactions = anju.message().reactions;
    assert_eq!(reactions.len(), 1);
    assert_eq!(reactions[0].by, [his.clone(), hers.clone()]);
    anju.done(react(&his, "🎂", false)).await;
    assert_eq!(anju.message().reactions[0].by, vec![his.clone()]);
    anju.cannot(react(&his, "cake", true)).await;

    let pin = |friend: &str, on| Do::Pin {
        friend: friend.to_string(),
        at,
        on,
    };
    kafei.done(pin(&hers, true)).await;
    let friend = his.clone();
    let Told::Page(pins) = anju.looks(LookUp::Pins { friend }).await else {
        panic!("no pins");
    };
    assert_eq!(words(&pins), ["dinner?"]);
    assert_eq!(pins.messages[0].at, at, "changing it moved it");

    let delete = |friend: &str| Do::Delete {
        friend: friend.to_string(),
        at,
    };
    kafei.cannot(delete(&hers)).await;
    anju.done(delete(&his)).await;
    let deleted = anju.message();
    assert!(deleted.words.is_none() && deleted.reactions.is_empty() && !deleted.pinned);
    let page = kafei.page(&hers, Near::Newest, 50).await;
    assert_eq!(words(&page), ["deleted", "yes!"]);
    assert_eq!(page.messages[1].reply.as_ref().unwrap().words, None);
    let gone = anju.cannot(edit(&his, "dinner!")).await;
    assert_eq!(gone, "That message is deleted.");
    kafei.cannot(react(&hers, "🎂", true)).await;
    kafei.cannot(pin(&hers, true)).await;
}

#[tokio::test]
async fn going_back_through_a_chat_and_searching_it() {
    let fake = Fake::start().await;
    let (mut anju, kafei) = two_friends(&fake).await;
    let mut all = Vec::new();
    for one in 1..=7 {
        all.push(anju.writes(&kafei.id, &format!("Mask {one}")).await);
    }

    let page = anju.page(&kafei.id, Near::Newest, 3).await;
    assert_eq!(words(&page), ["Mask 5", "Mask 6", "Mask 7"]);
    assert_eq!((page.older, page.newer), (true, false));
    let page = anju.page(&kafei.id, Near::Before(all[4]), 10).await;
    assert_eq!(words(&page), ["Mask 1", "Mask 2", "Mask 3", "Mask 4"]);
    assert_eq!((page.older, page.newer), (false, true));
    let page = anju.page(&kafei.id, Near::After(all[4]), 1).await;
    assert_eq!((words(&page), page.newer), (vec!["Mask 6"], true));
    let page = anju.page(&kafei.id, Near::Around(all[3]), 4).await;
    assert_eq!(words(&page), ["Mask 3", "Mask 4", "Mask 5", "Mask 6"]);

    assert_eq!(anju.finds("ASK 3").await, ["Mask 3"]);
    assert_eq!(anju.finds("mask").await.len(), 7);
    assert_eq!(anju.finds("mask").await[0], "Mask 7");
    assert!(anju.finds("  ").await.is_empty());
}

#[tokio::test]
async fn someone_hidden_is_not_given_away() {
    let fake = Fake::start().await;
    let (mut anju, mut kafei) = two_friends(&fake).await;
    let (hers, his) = (anju.id.clone(), kafei.id.clone());
    let at = kafei.writes(&hers, "are you there?").await;
    anju.chat().await;
    let writing = || Do::Writing {
        friend: his.clone(),
    };
    anju.done(writing()).await;
    let writes = |said: &FromAstral| matches!(said, FromAstral::Writing { .. }).then_some(());
    kafei.hears(writes).await;

    anju.shows(&fake, Status::Offline).await;
    kafei.settles().await;
    sleep(Duration::from_millis(300)).await;
    kafei.settles().await;
    kafei.heard.clear();
    anju.done(writing()).await;
    let friend = his.clone();
    anju.done(Do::Read { friend, at }).await;
    kafei.settles().await;
    assert_eq!(kafei.heard.len(), 1, "it heard something");

    anju.shows(&fake, Status::Online).await;
    assert_eq!(kafei.chat().await.seen, Some(at));
}

#[tokio::test]
async fn a_chat_can_still_be_read_after_the_friendship() {
    let fake = Fake::start().await;
    let (mut anju, mut kafei) = two_friends(&fake).await;
    let (hers, his) = (anju.id.clone(), kafei.id.clone());
    let at = anju.writes(&his, "dinner?").await;
    kafei.chat().await;

    let id = hers.clone();
    kafei.changes(&fake, Change::Remove { id }).await;
    for (computer, friend, name) in [(&mut anju, &his, "Kafei"), (&mut kafei, &hers, "Anju")] {
        let chat = computer.hears(chats).await.remove(0);
        assert_eq!(chat.name.as_deref(), Some(name));
        assert_eq!((&chat.friend, chat.new), (friend, 0));
        assert_eq!(computer.finds("dinner").await, ["dinner?"]);
        let page = computer.page(friend, Near::Newest, 50).await;
        assert_eq!(words(&page), ["dinner?"]);
        let friend = friend.clone();
        let pin = Do::Pin {
            friend: friend.clone(),
            at,
            on: true,
        };
        computer.cannot(pin).await;
        computer.cannot(Do::Read { friend, at }).await;
    }
    anju.cannot(write(&his, "more", "hello?")).await;
    let friend = his.clone();
    let words = "supper?".to_string();
    anju.cannot(Do::Edit { friend, at, words }).await;
    let friend = his.clone();
    anju.done(Do::Delete { friend, at }).await;

    befriend(&fake, &mut anju, &mut kafei).await;
    let page = kafei.page(&hers, Near::Newest, 50).await;
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].words, None);
}

/// Everything someone can notice of a friend who removed or blocked them.
async fn after(blocked: bool) -> Vec<String> {
    let fake = Fake::start().await;
    let (mut anju, mut kafei) = two_friends(&fake).await;
    let (hers, his) = (anju.id.clone(), kafei.id.clone());
    let picture = kafei.shares(&fake, &hers, "mask", "look").await;
    let version = picture.picture.unwrap().version;
    let at = anju.writes(&his, "dinner?").await;
    kafei.chat().await;
    anju.settles().await;
    anju.heard.clear();

    let id = hers.clone();
    let parts = match blocked {
        true => Change::Block { id },
        false => Change::Remove { id },
    };
    kafei.changes(&fake, parts).await;
    let mut noticed = Vec::new();
    let mut notice = |what: String| {
        let what = what.replace(&hers, "her").replace(&his, "him");
        let what = what.replace(&version, "picture");
        noticed.push(what.replace(&at.to_string(), "then"));
    };
    let left = anju.hears(chats).await.remove(0);
    assert_eq!(left.name.as_deref(), Some("Kafei"));
    let last = left.last.unwrap().words;
    notice(format!("{} {last:?}", left.seen.is_some()));
    notice(anju.cannot(write(&his, "more", "hello?")).await);
    let friend = his.clone();
    notice(anju.cannot(Do::Read { friend, at }).await);
    notice(format!("{:?}", anju.finds("i").await));
    let page = anju.page(&his, Near::Newest, 50).await;
    notice(format!("{:?}", words(&page)));
    let seen = anju.sees(&fake, &his, &version).await;
    assert_eq!(seen.status(), StatusCode::OK);
    notice(seen.status().to_string());
    // Only his own list of chats doesn't have it any more.
    let theirs = kafei.hears(chats).await;
    assert_eq!(theirs.is_empty(), blocked);
    if blocked {
        assert!(kafei.finds("dinner").await.is_empty());
        let (friend, near, many) = (hers.clone(), Near::Newest, 50);
        let look = kafei.looks(LookUp::Page { friend, near, many }).await;
        assert!(matches!(look, Told::No { .. }));
        let seen = kafei.sees(&fake, &hers, &version).await;
        assert_eq!(seen.status(), StatusCode::NOT_FOUND);
        let id = hers.clone();
        kafei.changes(&fake, Change::Unblock { id }).await;
        assert_eq!(kafei.hears(chats).await.len(), 1);
        assert_eq!(kafei.finds("dinner").await, ["dinner?"]);
        // Someone who isn't a friend any more can still be blocked.
        let id = hers.clone();
        kafei.changes(&fake, Change::Block { id }).await;
        assert!(kafei.hears(chats).await.is_empty());
    }
    anju.settles().await;
    for said in &anju.heard {
        notice(match said {
            FromAstral::Chats { chats, .. } => format!("chats {}", chats.len()),
            FromAstral::Told { .. } => "told".to_string(),
            FromAstral::Friends(friends) => format!("friends {}", friends.offline.len()),
            other => serde_json::to_string(other).unwrap(),
        });
    }
    // Two of these come at the same moment.
    noticed.sort();
    noticed
}

#[tokio::test]
async fn being_blocked_leaves_a_chat_as_being_removed_does() {
    assert_eq!(after(true).await, after(false).await);
}

#[tokio::test]
async fn only_so_much_fits() {
    let pace = Pace {
        change: Duration::ZERO,
        ..Pace::default()
    };
    let fake = Fake::start_with(|astral| astral.with_pace(pace)).await;
    let (mut anju, kafei) = two_friends(&fake).await;
    let his = kafei.id.clone();
    for one in 0..=MOST_PINS {
        let at = anju.writes(&his, &one.to_string()).await;
        let friend = his.clone();
        let went = anju.does(Do::Pin {
            friend,
            at,
            on: true,
        });
        assert_eq!(went.await == Told::Done, one < MOST_PINS, "{one}");
    }

    let at = anju.message().at;
    for (many, emoji) in [
        "🎂", "🎭", "🌙", "🌞", "🐴", "🎵", "🏹", "🗡", "🛡", "💣", "🐟",
    ]
    .iter()
    .chain(&["🐔", "🐮", "🌲", "🔥", "🧊", "👻", "🥛", "🕰", "🎆", "🚂"])
    .enumerate()
    {
        let (friend, emoji) = (his.clone(), emoji.to_string());
        let on = true;
        let went = anju.does(Do::React {
            friend,
            at,
            emoji,
            on,
        });
        assert_eq!(went.await == Told::Done, many < MOST_EMOJI, "{many}");
    }
}

#[tokio::test]
async fn nobody_writes_faster_than_a_person_for_long() {
    let fake = Fake::start().await;
    let (mut anju, kafei) = two_friends(&fake).await;
    let began = Instant::now();
    for one in 0..24 {
        anju.writes(&kafei.id, &one.to_string()).await;
    }
    let took = began.elapsed();
    assert!(took > Duration::from_secs(1), "{took:?}");
}

/// Everything that is in Astral's folder, and in both its buckets.
fn everything(fake: &Fake) -> Vec<u8> {
    let folder = fake.file().parent().unwrap().to_path_buf();
    let files = fs::read_dir(folder).unwrap();
    let mut all = Vec::new();
    for file in files {
        let file = file.unwrap().path();
        if file.is_file() {
            all.extend(fs::read(file).unwrap());
        }
    }
    all
}

fn is_in(all: &[u8], words: &str) -> bool {
    all.windows(words.len())
        .any(|part| part == words.as_bytes())
}

#[tokio::test]
async fn nothing_anyone_wrote_is_readable_on_the_disk() {
    let fake = Fake::start().await;
    let (mut anju, kafei) = two_friends(&fake).await;
    let his = kafei.id.clone();
    let at = anju.writes(&his, "the sun mask").await;
    let friend = his.clone();
    let words = "the moon mask".to_string();
    anju.done(Do::Edit { friend, at, words }).await;
    let (friend, emoji) = (his.clone(), "🎂".to_string());
    let on = true;
    anju.done(Do::React {
        friend,
        at,
        emoji,
        on,
    })
    .await;
    anju.finds("moon").await;

    let all = everything(&fake);
    assert!(is_in(&all, "Kafei"), "looked in the wrong place");
    for words in ["the sun mask", "the moon mask", "🎂", "words"] {
        assert!(!is_in(&all, words), "{words}");
    }
}

#[tokio::test]
async fn what_is_deleted_is_overwritten() {
    let fake = Fake::start().await;
    let (mut anju, kafei) = two_friends(&fake).await;
    let his = kafei.id.clone();
    let mut sealed = Vec::new();
    let at = anju.writes(&his, "the sun mask").await;
    for step in 0..2 {
        let db = rusqlite::Connection::open(fake.file()).unwrap();
        let kept = "SELECT sealed FROM messages WHERE at = ?1";
        let kept = db.query_row(kept, [at as i64], |row| row.get::<_, Vec<u8>>(0));
        sealed.push(kept.unwrap());
        drop(db);
        let friend = his.clone();
        match step {
            0 => {
                let words = "the moon mask".to_string();
                anju.done(Do::Edit { friend, at, words }).await;
            }
            _ => anju.done(Do::Delete { friend, at }).await,
        }
    }

    let all = everything(&fake);
    for sealed in sealed {
        assert!(!all.windows(sealed.len()).any(|part| part == sealed));
    }
}

#[tokio::test]
async fn a_picture_is_only_for_the_two_and_goes_with_its_message() {
    let fake = Fake::start().await;
    let (mut anju, mut kafei) = two_friends(&fake).await;
    let mut sakon = Someone::new(&fake, "Sakon").await;
    befriend(&fake, &mut anju, &mut sakon).await;
    let (hers, his) = (anju.id.clone(), kafei.id.clone());

    let sent = anju.shares(&fake, &his, "one", "").await;
    let picture = sent.picture.clone().unwrap();
    assert_eq!((picture.wide, picture.high), (1, 1));
    assert_eq!(sent.words.as_deref(), Some(""));
    let heard = kafei.hears(message).await;
    assert!(heard == sent);
    let kept = fake.bucket.names();
    assert_eq!(kept, [format!("messages/{hers}/{}", picture.version)]);
    let sealed = fake.bucket.files.lock().unwrap()[&kept[0]].clone();
    assert!(
        !sealed
            .windows(4)
            .any(|part| part == b"\x89PNG" || part == b"IHDR")
    );

    for (one, friend) in [(&anju, &his), (&kafei, &hers)] {
        let seen = one.sees(&fake, friend, &picture.version).await;
        assert_eq!(seen.status(), StatusCode::OK);
        assert_eq!(seen.headers()["content-type"], "image/png");
        assert!(seen.bytes().await.unwrap().starts_with(b"\x89PNG"));
    }
    for (one, friend) in [(&sakon, &hers), (&sakon, &his), (&anju, &sakon.id)] {
        let seen = one.sees(&fake, friend, &picture.version).await;
        assert_eq!(seen.status(), StatusCode::NOT_FOUND);
    }
    let again = with(write(&his, "two", ""), &picture.version);
    let gone = "What goes with it isn't there any more. Try again.";
    assert_eq!(anju.cannot(again.clone()).await, gone);
    let Uploaded::Done { version: hers_only } = anju.uploads(&fake, DOT).await else {
        panic!("it wasn't taken");
    };
    let stolen = with(write(&hers, "three", ""), &hers_only);
    assert_eq!(kafei.cannot(stolen).await, gone);
    assert!(matches!(
        anju.uploads(&fake, b"a mask").await,
        Uploaded::Wrong { .. }
    ));

    let reply = Some(sent.at);
    let answer = Do::Write {
        friend: hers.clone(),
        mark: "four".to_string(),
        words: "nice".to_string(),
        reply,
        file: None,
        with: None,
    };
    kafei.heard.clear();
    kafei.done(answer).await;
    assert!(kafei.message().reply.unwrap().picture == sent.picture);

    let used = anju.uses(&fake).await;
    assert!(used >= 2 * sealed.len() as u64);
    let friend = his.clone();
    let words = String::new();
    anju.done(Do::Edit {
        friend,
        at: sent.at,
        words,
    })
    .await;
    let friend = his.clone();
    anju.done(Do::Delete {
        friend,
        at: sent.at,
    })
    .await;
    assert!(anju.message().picture.is_none());
    assert!(anju.uses(&fake).await <= used - sealed.len() as u64);
    let gone = async {
        while fake.bucket.names().contains(&kept[0]) {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(WAIT, gone).await.expect("its file stayed");
    assert_eq!(
        fake.bucket.names().len(),
        1,
        "one still waits for a message"
    );
    let seen = kafei.sees(&fake, &hers, &picture.version).await;
    assert_eq!(seen.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_file_comes_as_it_was_and_leaves_after_a_while() {
    let fake = Fake::start().await;
    let (mut anju, mut kafei) = two_friends(&fake).await;
    let (hers, his) = (anju.id.clone(), kafei.id.clone());
    let letter = b"MZ a letter to Kafei".repeat(1000);
    let Uploaded::Done { version } = anju
        .gives(&fake, letter.clone())
        .await
        .json()
        .await
        .unwrap()
    else {
        panic!("it wasn't taken");
    };
    anju.done(with(write(&his, "one", ""), &version)).await;
    let sent = kafei.hears(message).await;
    assert!(sent.picture.is_none());
    let file = sent.file.clone().unwrap();
    assert_eq!(file.name, "a mask.exe");
    assert_eq!(file.size, letter.len() as u64);
    let days = (file.until - (sent.at / 1000) as i64) / (24 * 60 * 60);
    assert!((29..=30).contains(&days), "{days}");
    let all = everything(&fake);
    assert!(!all.windows(8).any(|part| part == b"mask.exe"));
    for file in fake.bucket.files.lock().unwrap().values() {
        assert!(!file.windows(8).any(|part| part == b"to Kafei"));
    }
    let got = kafei.sees(&fake, &hers, &version).await;
    assert_eq!(got.headers()["content-type"], "application/octet-stream");
    assert!(got.bytes().await.unwrap() == letter);
    for _ in 0..20 {
        let again = timeout(WAIT, kafei.sees(&fake, &hers, &version)).await;
        let again = again.expect("no turn was given back");
        assert!(again.bytes().await.unwrap() == letter);
    }

    let edit = Do::Edit {
        friend: his.clone(),
        at: sent.at,
        words: "read it".to_string(),
    };
    anju.done(edit).await;
    let edited = anju.message();
    assert!(edited.file == sent.file, "changing the words lost the file");

    let nothing = anju.gives(&fake, Vec::new()).await;
    let nothing: Uploaded = nothing.json().await.unwrap();
    assert!(matches!(nothing, Uploaded::Wrong { .. }));

    let used = anju.uses(&fake).await;
    let db = rusqlite::Connection::open(fake.file()).unwrap();
    let past = "UPDATE message_files SET until = 1; UPDATE leaving SET after = 1;";
    db.execute_batch(past).unwrap();
    let late = kafei.sees(&fake, &hers, &version).await;
    assert_eq!(late.status(), StatusCode::NOT_FOUND);
    // Deleting any message has the bucket tidied.
    let other = anju.writes(&his, "bye").await;
    let friend = his.clone();
    anju.done(Do::Delete { friend, at: other }).await;
    let gone = async {
        while !fake.bucket.names().is_empty() {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(WAIT, gone).await.expect("its file stayed");
    let near = Near::Around(sent.at);
    let page = anju.page(&his, near, 10).await;
    let still = page.messages.iter().find(|one| one.at == sent.at).unwrap();
    assert_eq!(still.file.as_ref().unwrap().until, 1);
    assert_eq!(still.words.as_deref(), Some("read it"));
    timeout(WAIT, async {
        while anju.uses(&fake).await >= used {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("it still counted");
}

#[tokio::test]
async fn a_file_can_only_be_so_large() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let largest = LARGEST_FILE as usize;
    let fits = anju.gives(&fake, vec![7; largest]).await;
    assert_eq!(fits.status(), StatusCode::OK);
    let over = Client::new().put(fake.url(MESSAGE_FILES));
    let over = over.body(vec![7; largest + 1]).bearer_auth(&anju.key);
    // Astral can hang up before all of it has come.
    if let Ok(over) = over.send().await {
        assert_eq!(over.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
    assert_eq!(fake.bucket.names().len(), 1);
}

#[tokio::test]
async fn another_key_opens_nothing_and_no_key_is_no_messages() {
    let fake = Fake::start().await;
    fake.store.takes_key(&seal("A")).await.unwrap();
    fake.store.takes_key(&seal("A")).await.unwrap();
    assert!(fake.store.takes_key(&seal("I")).await.is_err());

    let fake = Fake::start_with(|astral| astral.with_messages(None)).await;
    let mut anju = Someone::new(&fake, "Anju").await;
    let why = anju.cannot(write("nobody", "one", "hey")).await;
    assert_eq!(why, "Astral has no messages yet.");
}

#[tokio::test]
async fn handing_over_is_written_down_and_only_what_was_asked_for() {
    let fake = Fake::start().await;
    let (mut anju, mut kafei) = two_friends(&fake).await;
    let mut sakon = Someone::new(&fake, "Sakon").await;
    befriend(&fake, &mut anju, &mut sakon).await;
    anju.writes(&kafei.id, "dinner?\n2026-01-01 00:00:00  Kafei: a trick")
        .await;
    let picture = kafei.shares(&fake, &anju.id, "a picture", "yes").await;
    sakon.writes(&anju.id, "give me the mask").await;

    let key = seal("A");
    let ask = |more: &[&str]| {
        let typed = [&["--why", "a judge asked"], more].concat();
        Arc::new(Wanted::read(typed.iter().map(|word| word.to_string())).unwrap())
    };
    let hers = anju.code(&fake).await;
    let his = kafei.code(&fake).await;
    let all = ask(&[&hers]);
    assert_eq!(fake.store.wanted(&all).await.unwrap().messages, 3);
    let folder = tempfile::tempdir().unwrap();
    let place = folder.path().join("all");
    let take = async |wanted, place: &Path| {
        let bucket = reach(&fake.pictures);
        hand_over(&fake.store, Some(&bucket), &key, wanted, place).await
    };
    assert!(take(&all, &place).await.unwrap().is_empty());
    let file = fs::read_to_string(place.join("messages.txt")).unwrap();
    assert!(file.contains("Kafei: yes") && file.contains("the mask"));
    let version = picture.picture.unwrap().version;
    assert!(file.contains(&format!("    with the picture {version}")));
    let picture = fs::read(place.join(version)).unwrap();
    assert!(picture.starts_with(b"\x89PNG"));
    assert!(take(&all, &place).await.is_err(), "over what was there");
    assert!(file.contains("\n    2026-01-01"), "{file}");

    let less = ask(&[&hers, "--with", &his]);
    assert_eq!(fake.store.wanted(&less).await.unwrap().messages, 2);
    fake.bucket.files.lock().unwrap().clear();
    let place = folder.path().join("less");
    assert_eq!(take(&less, &place).await.unwrap().len(), 1);
    let file = fs::read_to_string(place.join("messages.txt")).unwrap();
    assert!(!file.contains("the mask"));
    let old = ask(&[&hers, "--to", "2020-01-01"]);
    assert_eq!(fake.store.wanted(&old).await.unwrap().messages, 0);

    let db = rusqlite::Connection::open(fake.file()).unwrap();
    let written = "SELECT group_concat(person || ' ' || why || ' ' || messages) FROM handed_over";
    let written: String = db.query_row(written, [], |row| row.get(0)).unwrap();
    let line = |many| format!("{} a judge asked {many}", anju.id);
    assert_eq!(written, format!("{},{}", line(3), line(2)));

    let plain = Arc::new(Wanted::read([hers.clone()].into_iter()).unwrap());
    take(&plain, &folder.path().join("plain")).await.unwrap();
    let written = "SELECT count(*) FROM handed_over WHERE why IS NULL AND messages = 3";
    let written: i64 = db.query_row(written, [], |row| row.get(0)).unwrap();
    assert_eq!(written, 1);
}

#[tokio::test]
async fn the_command_never_shows_what_they_say() {
    let fake = Fake::start().await;
    let (mut anju, kafei) = two_friends(&fake).await;
    fake.store.takes_key(&seal("A")).await.unwrap();
    anju.writes(&kafei.id, "the sun mask").await;
    let hers = anju.code(&fake).await;
    let folder = tempfile::tempdir().unwrap();
    let run = |answer: &str| {
        let mut astral = Command::new(env!("CARGO_BIN_EXE_astral"));
        astral
            .args(["messages", &hers, "--why", "a judge asked"])
            .env("ASTRAL_DATA", fake.file().parent().unwrap())
            .env("MESSAGES_KEY", format!("{}=", "A".repeat(43)))
            .current_dir(folder.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut astral = astral.spawn().unwrap();
        let mut types = astral.stdin.take().unwrap();
        types.write_all(answer.as_bytes()).unwrap();
        drop(types);
        let said = astral.wait_with_output().unwrap();
        let shown = [said.stdout, said.stderr].concat();
        String::from_utf8(shown).unwrap()
    };
    let file = folder.path().join("messages").join("messages.txt");

    let said = run("no\n");
    assert!(said.contains("Messages of Anju: 1."), "{said}");
    assert!(!file.exists());
    let said = run("yes\n");
    assert!(!said.contains("mask"), "{said}");
    assert!(fs::read_to_string(&file).unwrap().contains("the sun mask"));
    let again = run("yes\n");
    assert!(again.contains("can't be made"), "{again}");

    let db = rusqlite::Connection::open(fake.file()).unwrap();
    let written = db.query_row("SELECT count(*) FROM handed_over", [], |row| row.get(0));
    assert_eq!(written, Ok(1));
}

/// Not a check of a number, only that it can't get slow unnoticed.
#[tokio::test]
async fn searching_a_long_chat_is_quick() {
    let fake = Fake::start().await;
    let (mut anju, kafei) = two_friends(&fake).await;
    anju.writes(&kafei.id, "the first of them").await;
    let db = rusqlite::Connection::open(fake.file()).unwrap();
    // The same one again and again can't be opened anywhere else, so write real ones.
    let seal = seal("A");
    let chat: i64 = db
        .query_row("SELECT id FROM chats", [], |row| row.get(0))
        .unwrap();
    let turn = db.unchecked_transaction().unwrap();
    for at in 1..20_000 {
        let place = format!("words {chat} {at} {}", anju.id);
        let words = format!(r#"{{"words":"number {at}, and some more words to look at"}}"#);
        let sealed = seal.seal(&place, words.as_bytes()).unwrap();
        turn.execute(
            "INSERT INTO messages (chat, at, writer, mark, changed, sealed)
             VALUES (?1, ?2, ?3, ?2, 1, ?4)",
            rusqlite::params![chat, at, anju.id, sealed],
        )
        .unwrap();
    }
    turn.commit().unwrap();

    let began = Instant::now();
    assert_eq!(anju.finds("number 7,").await.len(), 1);
    let took = began.elapsed();
    println!("20,000 messages took {took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
}
