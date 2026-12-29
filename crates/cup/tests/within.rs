//! Communion inside another program: everything in `cup.rs` once more, typed next to it,
//! and then called directly.

#[path = "cup.rs"]
mod cup_tests;

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use cup::{Answer, Ask, Communion, Get, Guest, Home, How, Keys, NotOn, Watching};
use cup_tests::computer::{Computer, Memory};
use cup_tests::fake::{self, Fake};
use shared::{CallHeard, Change, Do, Heard, Make, News, Play};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

const SOON: Duration = Duration::from_secs(20);

/// Whoever sits in front of it, if anybody does.
struct Someone(Option<&'static str>);

const NOBODY: Someone = Someone(None);

impl Guest for Someone {
    fn is_there(&self) -> bool {
        self.0.is_some()
    }

    fn browser(&self, _: &str) {}

    async fn name(&self, _: Option<&str>, why: Option<&str>) -> Result<Option<String>> {
        assert_eq!(why, None);
        Ok(self.0.map(str::to_string))
    }
}

struct Bombers {
    communion: Communion,
    keys: Arc<Memory>,
    home: Home,
    _folder: TempDir,
}

impl Bombers {
    fn new(fake: &Fake) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path().join("communion"), &fake.url("")).unwrap();
        let keys = Arc::new(Memory::default());
        Self {
            communion: open(&home, &keys).expect("another has the folder"),
            keys,
            home,
            _folder: folder,
        }
    }

    async fn on(fake: &Fake, id: &str, name: &'static str) -> Self {
        *fake.discord.who.lock().unwrap() = Some((id.to_string(), name.to_string()));
        let bombers = Self::new(fake);
        let on = bombers.communion.on(Someone(Some(name))).await.unwrap();
        assert_eq!(on.name, name);
        bombers
    }

    async fn ask(&self, ask: Ask) -> Answer {
        self.communion.ask(ask).await.expect("it is off")
    }

    async fn code(&self) -> String {
        match self.ask(Ask::Friends).await {
            Answer::Friends(friends) => friends.code,
            other => panic!("{other:?}"),
        }
    }
}

fn open(home: &Home, keys: &Arc<Memory>) -> Option<Communion> {
    let show = |page: &str| drop(tokio::spawn(reqwest::get(page.to_string())));
    Communion::with(home.clone(), keys.clone(), Box::new(show)).unwrap()
}

async fn sees<T>(screen: &Watching, like: impl Fn(News) -> Option<T>) -> T {
    let hear = async {
        loop {
            let news = screen.hear().await.unwrap().expect("it went off");
            if let Some(found) = like(news) {
                return found;
            }
        }
    };
    timeout(SOON, hear).await.expect("never saw it")
}

#[tokio::test]
async fn it_goes_on_and_off_from_inside() {
    let fake = Fake::start().await;
    let bombers = Bombers::new(&fake);
    let communion = &bombers.communion;
    assert!(!communion.is_on() && !communion.off().await);
    assert!(communion.ask(Ask::Who).await.is_none() && communion.watch().is_none());
    let not = communion.on(NOBODY).await.unwrap_err();
    assert_eq!(not.downcast_ref(), Some(&NotOn::SignedOut));

    let on = communion.on(Someone(Some("Innkeeper"))).await.unwrap();
    assert_eq!((on.name.as_str(), on.how), ("Innkeeper", How::New));
    assert_eq!(communion.on(NOBODY).await.unwrap().how, How::Already);
    assert!(open(&bombers.home, &bombers.keys).is_none(), "two at once");

    let (screen, calls) = (communion.watch().unwrap(), communion.calls().unwrap());
    let first = calls.hear().await.unwrap();
    assert_eq!(first, Some(CallHeard::Line { connected: true }));
    assert!(communion.off().await && !communion.is_on());
    let ends = async {
        while screen.hear().await.unwrap().is_some() {}
        while calls.hear().await.unwrap().is_some() {}
    };
    timeout(SOON, ends).await.expect("still open");

    assert_eq!(communion.on(NOBODY).await.unwrap().how, How::Back);
    bombers.keys.save("old").unwrap();
    communion.off().await;
    let not = communion.on(NOBODY).await.unwrap_err();
    assert_eq!(not.downcast_ref(), Some(&NotOn::RanOut));
}

#[tokio::test]
async fn typed_next_to_it_turns_the_same_one_on_and_off() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    let communion = computer.communion.as_ref().unwrap();
    computer.on().await;
    timeout(SOON, communion.until(true)).await.unwrap();
    assert!(communion.ask(Ask::Who).await.is_some());

    computer.off().await;
    timeout(SOON, communion.until(false)).await.unwrap();
    assert_eq!(communion.on(NOBODY).await.unwrap().how, How::Back);
    assert_eq!(computer.on().await, "You're already connected, Anju.");
}

#[tokio::test]
async fn two_friends_write_and_play() {
    let fake = Fake::start().await;
    let anju = Bombers::on(&fake, "7", "Anju").await;
    let kafei = Bombers::on(&fake, "8", "Kafei").await;
    let screen = anju.communion.watch().unwrap();
    let code = anju.code().await;
    kafei.ask(Ask::Change(Change::Add { code })).await;
    let asking = |news| match news {
        News::Friends(friends) => friends.asking.first().map(|one| one.id.clone()),
        _ => None,
    };
    let friend = sees(&screen, asking).await;
    let accept = Change::Accept { id: friend.clone() };
    anju.ask(Ask::Change(accept)).await;

    let hears = kafei.communion.watch().unwrap();
    let words = "the mask is in the box".to_string();
    let write = Do::Write {
        friend: friend.clone(),
        mark: "1".to_string(),
        words: words.clone(),
        reply: None,
        file: None,
        with: None,
    };
    assert_eq!(anju.ask(Ask::Chat(write)).await, Answer::Chatted(None));
    let message = |news| match news {
        News::Message { message, .. } => message.words,
        _ => None,
    };
    assert_eq!(sees(&hears, message).await, words);

    let hosts = anju.communion.play().unwrap();
    let plays = kafei.communion.play().unwrap();
    plays.say(Play::Watch);
    hosts.say(Play::Make(Make {
        game: "connect-four".to_string(),
        version: "6.0.0".to_string(),
        seats: 2,
        waits: 60,
        moves: true,
    }));
    let made = async {
        while !matches!(hosts.hear().await.unwrap(), Some(Heard::Lobby(_))) {}
        hosts.say(Play::Invite { friend });
        loop {
            if let Some(Heard::Yours { invites, .. }) = plays.hear().await.unwrap()
                && let Some(invite) = invites.into_iter().next()
            {
                return invite.name;
            }
        }
    };
    assert_eq!(timeout(SOON, made).await.unwrap(), "Anju");
}

#[tokio::test]
async fn it_goes_off_when_the_sign_in_is_taken_away() {
    let fake = Fake::start().await;
    let here = Bombers::on(&fake, "7", "Anju").await;
    let other = Bombers::on(&fake, "7", "Anju").await;
    let Answer::Devices(devices) = other.ask(Ask::Devices).await else {
        panic!("no devices");
    };
    let id = devices.into_iter().find(|device| !device.here).unwrap().id;
    let out = other.ask(Ask::SignOutDevice(id)).await;
    assert_eq!(out, Answer::SignedOut(true));

    timeout(SOON, here.communion.until(false)).await.unwrap();
    let not = here.communion.on(NOBODY).await.unwrap_err();
    assert_eq!(not.downcast_ref(), Some(&NotOn::RanOut));
    assert!(other.communion.is_on());
}

#[tokio::test]
async fn letting_go_of_it_frees_the_folder() {
    let fake = Fake::start().await;
    let Bombers {
        communion,
        keys,
        home,
        _folder,
    } = Bombers::on(&fake, "7", "Anju").await;
    let screen = communion.watch().unwrap();
    drop(communion);
    let ends = async {
        while screen.hear().await.unwrap().is_some() {}
        loop {
            if let Some(again) = open(&home, &keys) {
                return again;
            }
            sleep(Duration::from_millis(20)).await;
        }
    };
    let again = timeout(SOON, ends).await.expect("still held");
    assert_eq!(again.on(NOBODY).await.unwrap().how, How::Back);
}

/// Bombers' tasks move between threads.
#[tokio::test]
async fn all_of_it_can_be_waited_for_in_a_task() {
    let fake = Fake::start().await;
    let bombers = Bombers::new(&fake);
    let went = tokio::spawn(async move {
        let communion = &bombers.communion;
        communion.on(Someone(Some("Anju"))).await.unwrap();
        let (screen, plays) = (communion.watch().unwrap(), communion.play().unwrap());
        let heard = (screen.hear().await.unwrap(), plays.hear().await.unwrap());
        assert!(heard.0.is_some() && heard.1.is_some());
        let get = Get {
            thing: "fuse".to_string(),
            into: bombers.home.folder.join("library"),
            bombers: u32::MAX,
            check: true,
        };
        assert!(!communion.get(get, |_| {}).await, "nothing is there");
        communion.off().await
    });
    assert!(went.await.unwrap());
}

/// Whoever calls may have one thread and nothing else on it, and mustn't be held up.
#[test]
fn it_needs_nothing_from_whoever_calls() {
    let folder = tempfile::tempdir().unwrap();
    let home = || Home::alone(folder.path().join("communion")).unwrap();
    let bare = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let communion = Communion::open(home()).unwrap().unwrap();
    bare.block_on(async {
        // No page is ever opened for an Astral that isn't there.
        let not = communion.on(Someone(Some("Anju"))).await.unwrap_err();
        assert_eq!(not.downcast_ref(), Some(&NotOn::NoAstral));
        assert!(communion.ask(Ask::Who).await.is_none() && !communion.off().await);

        let get = Get {
            thing: "fuse".to_string(),
            into: folder.path().join("library"),
            bombers: u32::MAX,
            check: true,
        };
        let (tells, told) = std::sync::mpsc::channel();
        let went = communion.get(get, move |_| {
            let by = std::thread::current().name().map(str::to_string);
            tells.send(by).unwrap();
        });
        assert!(!went.await);
        assert_eq!(told.iter().last().unwrap().unwrap(), "communion");
        drop(communion);
    });
    let again = || Communion::open(home()).unwrap();
    let end = std::time::Instant::now() + SOON;
    while again().is_none() {
        assert!(std::time::Instant::now() < end, "still held");
        std::thread::sleep(Duration::from_millis(20));
    }
}
