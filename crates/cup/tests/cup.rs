//! The real `cup`, with a real Astral and a pretend Discord.

#[path = "../../astral/tests/fake/mod.rs"]
mod fake;

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use cup::{Act, Answer, Ask, Cup, Home, Keys, Program, ask, my_page, page};
use fake::Fake;
use fake::bucket::DOT;
use shared::{End, Heard, Lobby, Make, Play, Say, Status, Thing, To, Why};
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::sync::watch;
use tokio::time::{sleep, timeout};

const NEW: &str = "Welcome to Bombers, Anju!";
const BACK: &str = "Welcome back, Anju!";

// The computer's own password store is left alone.
#[derive(Default)]
struct Memory(Mutex<Option<String>>);

impl Keys for Memory {
    fn load(&self) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn save(&self, key: &str) -> Result<()> {
        *self.0.lock().unwrap() = Some(key.to_string());
        Ok(())
    }
}

/// Someone's computer. Whatever happens in a test, no `cup` is left on.
struct Computer {
    cup: Arc<Cup>,
    keys: Arc<Memory>,
    shown: Arc<AtomicUsize>,
    _folder: TempDir,
}

impl Computer {
    /// Whoever is asked something here presses Enter.
    fn new(astral: &str) -> Self {
        Self::typing(astral, &[""])
    }

    fn typing(astral: &str, typed: &[&str]) -> Self {
        let typed: Vec<_> = typed.iter().rev().map(|line| line.to_string()).collect();
        let typed = Mutex::new(typed);
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().to_path_buf();
        let keys = Arc::new(Memory::default());
        let shown = Arc::new(AtomicUsize::default());
        let count = shown.clone();
        let cup = Cup {
            home: Home::new(home, astral).unwrap(),
            keys: keys.clone(),
            program: env!("CARGO_BIN_EXE_cup").into(),
            show: Box::new(move |page| {
                count.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(reqwest::get(page.to_string()));
            }),
            ask: Arc::new(move |_| typed.lock().unwrap().pop().context("asked too often")),
            here: Arc::new(|| Some((47.475, -122.21))),
        };
        Self {
            cup: Arc::new(cup),
            keys,
            shown,
            _folder: folder,
        }
    }

    async fn on(&self) -> String {
        self.cup.on().await.unwrap()
    }

    async fn off(&self) -> String {
        self.cup.off().await.unwrap()
    }

    async fn is(&self) -> Option<Answer> {
        ask(&self.cup.home, &Ask::Who).await.unwrap()
    }

    async fn until_connected(&self, wanted: bool) {
        let is =
            |answer| matches!(answer, Some(Answer::On { connected, .. }) if connected == wanted);
        let wait = async {
            while !is(self.is().await) {
                sleep(Duration::from_millis(50)).await;
            }
        };
        timeout(Duration::from_secs(20), wait).await.unwrap();
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        let cup = self.cup.clone();
        let off = move || Runtime::new().unwrap().block_on(cup.off());
        let _ = std::thread::spawn(off).join();
    }
}

#[tokio::test]
async fn on_and_off() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    assert_eq!(computer.off().await, "You're already disconnected.");

    assert_eq!(computer.on().await, NEW);
    assert_eq!(computer.on().await, "You're already connected, Anju.");
    let bye = "You're disconnected. Goodbye, Anju!";
    assert_eq!(computer.off().await, bye);
    assert_eq!(computer.is().await, None);

    assert_eq!(computer.on().await, BACK);
    assert_eq!(computer.shown.load(Ordering::SeqCst), 1, "signed in twice");
}

#[tokio::test]
async fn someone_new_is_asked_their_name_until_it_is_one() {
    let fake = Fake::start().await;
    let computer = Computer::typing(&fake.url(""), &["A", "Innkeeper"]);

    assert_eq!(computer.on().await, "Welcome to Bombers, Innkeeper!");
    computer.off().await;
    computer.keys.save("old").unwrap();
    assert_eq!(
        computer.on().await,
        "Welcome back, Innkeeper!",
        "asked again"
    );
}

/// Someone else at their own computer, on already.
async fn on_as(fake: &Fake, id: &str, name: &str, typed: &[&str]) -> Computer {
    *fake.discord.who.lock().unwrap() = Some((id.to_string(), name.to_string()));
    let computer = Computer::typing(&fake.url(""), typed);
    assert_eq!(computer.on().await, format!("Welcome to Bombers, {name}!"));
    computer
}

#[tokio::test]
async fn friends_from_the_first_code_to_the_end() {
    let fake = Fake::start().await;
    let anju = on_as(&fake, "7", "Anju", &[""]).await;
    let kafei = on_as(&fake, "8", "Kafei", &[""]).await;
    let sees = async |who: &Computer| page(&who.cup.friends().await.unwrap());
    let act = async |who: &Computer, act, name| who.cup.act(act, name).await.unwrap();
    let code = anju.cup.friends().await.unwrap().code;
    assert!(sees(&anju).await.contains(&format!("Your code is {code}")));

    let said = kafei.cup.add(&code).await.unwrap();
    assert_eq!(said, "You asked Anju to be your friend.");
    assert_eq!(sees(&kafei).await, "You asked\n  Anju");
    let asking = sees(&anju).await;
    assert!(
        asking.starts_with("Want to be your friend\n  Kafei\n"),
        "{asking}"
    );

    let said = act(&anju, Act::Accept, "kafei").await;
    assert_eq!(said, "You and Kafei are friends.");
    assert_eq!(sees(&kafei).await, "Online\n  Anju");
    anju.off().await;
    sleep(Duration::from_millis(300)).await;
    assert_eq!(sees(&kafei).await, "Offline\n  Anju");

    let told = kafei.cup.act(Act::Accept, "Sakon").await.unwrap_err();
    assert_eq!(told.to_string(), "Nobody called Sakon is asking.");
    act(&kafei, Act::Block, "Anju").await;
    assert_eq!(sees(&kafei).await, "Blocked\n  Anju");
    let told = kafei.cup.add(&code).await.unwrap_err().to_string();
    assert!(told.contains("cup unblock Anju"), "{told}");
    act(&kafei, Act::Unblock, "Anju").await;
    assert!(sees(&kafei).await.starts_with("Nobody yet."));
}

#[tokio::test]
async fn a_status_stays_as_it_was_set() {
    let fake = Fake::start().await;
    let anju = on_as(&fake, "7", "Anju", &[""]).await;
    let kafei = on_as(&fake, "8", "Kafei", &[""]).await;
    let code = anju.cup.friends().await.unwrap().code;
    kafei.cup.add(&code).await.unwrap();
    anju.cup.act(Act::Accept, "Kafei").await.unwrap();
    let sees = async |who: &Computer| page(&who.cup.friends().await.unwrap());
    let shows = async |status| anju.cup.status(status).await.unwrap();

    assert_eq!(shows(None).await, "Your friends see you as online.");
    let said = shows(Some(Status::Dnd)).await;
    assert_eq!(said, "Your friends see you as do not disturb.");
    assert_eq!(sees(&kafei).await, "Online\n  Anju (do not disturb)");

    let hidden = "You look offline to your friends. You're still connected.";
    assert_eq!(shows(Some(Status::Offline)).await, hidden);
    assert_eq!(sees(&kafei).await, "Offline\n  Anju");
    anju.off().await;
    anju.on().await;
    assert_eq!(shows(None).await, hidden);
    assert_eq!(sees(&anju).await, format!("Online\n  Kafei\n\n{hidden}"));
    assert_eq!(sees(&kafei).await, "Offline\n  Anju");
}

#[tokio::test]
async fn a_profile_and_who_sees_it() {
    let fake = Fake::start().await;
    let anju = on_as(&fake, "7", "Anju", &[""]).await;
    let kafei = on_as(&fake, "8", "Kafei", &[""]).await;
    let code = anju.cup.friends().await.unwrap().code;
    kafei.cup.add(&code).await.unwrap();
    anju.cup.act(Act::Accept, "Kafei").await.unwrap();
    let thing = |word| Thing::called(word).unwrap();
    let words = |all: &[&str]| all.iter().map(|word| word.to_string()).collect::<Vec<_>>();
    let sees = async || kafei.cup.view("anju").await.unwrap();
    assert_eq!(sees().await, "Anju\n  Nothing here yet.");

    let told = anju.cup.share(thing("birthday"), &words(&["close"])).await;
    let told = told.unwrap_err().to_string();
    assert!(told.contains("isn't on your profile yet"), "{told}");
    let said = anju
        .cup
        .fill(thing("about"), "I run the inn")
        .await
        .unwrap();
    assert_eq!(said, "About: I run the inn\n  seen by: all");
    let said = anju.cup.fill(thing("birthday"), "03-14").await.unwrap();
    assert_eq!(said, "Birthday: March 14\n  seen by: nobody");

    let told = anju.cup.share(thing("birthday"), &words(&["close"])).await;
    let told = told.unwrap_err().to_string();
    assert!(told.contains("no group called close"), "{told}");
    let said = anju.cup.join("close", &words(&["kafei"])).await.unwrap();
    assert_eq!(said, "close: Kafei");
    let said = anju.cup.share(thing("birthday"), &words(&["Close"])).await;
    assert_eq!(said.unwrap(), "Birthday: March 14\n  seen by: close");
    let page = "Anju\n  About: I run the inn\n  Birthday: March 14";
    assert_eq!(sees().await, page);
    let mine = my_page(&anju.cup.mine().await.unwrap());
    let page = "Anju\n  About: I run the inn\n    seen by: all\n  Birthday: March 14\n    \
                seen by: close\n\nAdd more: picture, banner, location, spotify, instagram, snapchat, \
                patreon, twitch, youtube, tiktok, x, reddit, github, steam, discord";
    assert_eq!(mine, page);
    anju.cup.fill(thing("spotify"), "@anju").await.unwrap();
    let mine = my_page(&anju.cup.mine().await.unwrap());
    assert!(
        mine.contains("Add more: picture, banner, location, instagram,"),
        "{mine}"
    );
    anju.cup.clear(thing("spotify")).await.unwrap();
    for all in ["all", "everyone"] {
        let said = anju.cup.share(thing("birthday"), &words(&[all])).await;
        assert_eq!(said.unwrap(), "Birthday: March 14\n  seen by: all");
    }
    let said = anju.cup.share(thing("birthday"), &words(&["close"])).await;
    assert_eq!(said.unwrap(), "Birthday: March 14\n  seen by: close");

    let two = anju
        .cup
        .share(thing("birthday"), &words(&["nobody", "close"]))
        .await;
    assert!(two.is_err());
    let said = anju.cup.leave("close", &[]).await.unwrap();
    assert!(said.starts_with("close is gone."));
    assert_eq!(sees().await, "Anju\n  About: I run the inn");
    anju.cup.clear(thing("about")).await.unwrap();
    assert_eq!(sees().await, "Anju\n  Nothing here yet.");
    let told = kafei.cup.view("Sakon").await.unwrap_err().to_string();
    assert_eq!(told, "You have no friend called Sakon.");
}

#[tokio::test]
async fn a_picture_and_a_friend_who_opens_it() {
    let fake = Fake::start().await;
    let anju = on_as(&fake, "7", "Anju", &[""]).await;
    let kafei = on_as(&fake, "8", "Kafei", &[""]).await;
    let code = anju.cup.friends().await.unwrap().code;
    kafei.cup.add(&code).await.unwrap();
    anju.cup.act(Act::Accept, "Kafei").await.unwrap();
    let picture = Thing::called("picture").unwrap();
    let file = anju.cup.home.folder.join("my picture.png");
    let typed = file.to_string_lossy().to_string();

    let told = anju.cup.fill(picture, &typed).await.unwrap_err();
    assert!(told.to_string().starts_with("There's no picture at"));
    std::fs::write(&file, "words").unwrap();
    let told = anju.cup.fill(picture, &typed).await.unwrap_err();
    assert!(told.to_string().contains("can't be opened"), "{told}");
    let told = kafei.cup.see("anju", picture).await.unwrap_err();
    assert_eq!(told.to_string(), "There's no picture on Anju's profile.");

    std::fs::write(&file, DOT).unwrap();
    let said = anju.cup.fill(picture, &typed).await.unwrap();
    assert_eq!(said, "Picture: added\n  seen by: all");
    let page = "Anju\n  Picture: type cup view Anju --picture";
    assert_eq!(kafei.cup.view("anju").await.unwrap(), page);

    let seen = || {
        let folder = std::fs::read_dir(kafei.cup.home.folder.join("seen"));
        let files = folder.into_iter().flatten();
        files.map(|file| file.unwrap().path()).collect::<Vec<_>>()
    };
    let shown = kafei.shown.load(Ordering::SeqCst);
    for _ in 0..2 {
        let said = kafei.cup.see("anju", picture).await.unwrap();
        assert_eq!(said, "Anju's picture is open.");
        assert_eq!(seen().len(), 1);
        assert!(std::fs::read(&seen()[0]).unwrap().starts_with(b"\x89PNG"));
    }
    assert_eq!(kafei.shown.load(Ordering::SeqCst), shown + 2);

    fake.bucket.down.store(true, Ordering::SeqCst);
    let told = anju.cup.fill(picture, &typed).await.unwrap_err();
    assert!(told.to_string().starts_with("Astral can't take pictures"));
    let told = kafei.cup.see("anju", picture).await.unwrap_err();
    assert!(told.to_string().contains("can't be reached"), "{told}");

    fake.bucket.down.store(false, Ordering::SeqCst);
    kafei.cup.see("anju", picture).await.unwrap();
    kafei.cup.act(Act::Remove, "Anju").await.unwrap();
    assert!(seen().is_empty(), "kept a picture of someone removed");
}

#[tokio::test]
async fn a_location_is_a_real_place() {
    let fake = Fake::start().await;
    let anju = on_as(&fake, "7", "Anju", &["", "2", "no", ""]).await;
    let location = Thing::called("location").unwrap();
    let lives = async |typed| anju.cup.fill(location, typed).await;
    let told = lives("Tokyo").await.unwrap_err().to_string();
    assert!(told.contains("still getting its list"), "{told}");
    fake.places.refresh().await.unwrap();

    let said = lives("東京").await.unwrap();
    assert!(said.starts_with("Location: Tokyo, Japan\n"), "{said}");
    assert!(said.contains("Time zone: Asia/Tokyo ("), "{said}");
    assert!(said.ends_with("there now)\n  seen by: nobody"), "{said}");

    let said = lives("Paris").await.unwrap();
    assert!(
        said.starts_with("Location: Paris, Texas, United States\n"),
        "{said}"
    );
    let told = lives("here").await.unwrap_err().to_string();
    assert_eq!(told, "Nothing changed.");
    let said = lives("Here").await.unwrap();
    assert!(
        said.starts_with("Location: Renton, Washington, United States\n"),
        "{said}"
    );
    let told = lives("Clock Town").await.unwrap_err().to_string();
    assert!(told.starts_with("No place called Clock Town."), "{told}");
}

#[tokio::test]
async fn a_computer_that_wont_say_where_it_is() {
    let fake = Fake::start().await;
    let mut anju = Computer::new(&fake.url(""));
    Arc::get_mut(&mut anju.cup).unwrap().here = Arc::new(|| None);
    anju.on().await;
    fake.places.refresh().await.unwrap();
    let location = Thing::called("location").unwrap();
    let told = anju
        .cup
        .fill(location, "here")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        told.contains("Turn location on in Windows Settings"),
        "{told}"
    );
    assert!(told.ends_with("or type a town instead."), "{told}");
    assert!(anju.cup.mine().await.unwrap().things.is_empty());
}

#[tokio::test]
async fn two_with_the_same_name_are_told_apart() {
    let fake = Fake::start().await;
    let anju = on_as(&fake, "7", "Anju", &["", "3", "2"]).await;
    let code = anju.cup.friends().await.unwrap().code;
    for id in ["8", "9"] {
        let kafei = on_as(&fake, id, "Kafei", &[""]).await;
        kafei.cup.add(&code).await.unwrap();
    }

    let told = anju.cup.act(Act::Accept, "Kafei").await.unwrap_err();
    assert!(told.to_string().contains("Nothing changed"), "{told}");
    let second = anju.cup.friends().await.unwrap().asking[1].id.clone();
    anju.cup.act(Act::Accept, "Kafei").await.unwrap();
    let friends = anju.cup.friends().await.unwrap();
    assert_eq!(friends.asking.len(), 1);
    assert_eq!(friends.offline[0].id, second);
}

#[tokio::test]
async fn friends_never_turn_cup_on() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    let told = computer.cup.friends().await.unwrap_err().to_string();
    assert_eq!(told, "cup is off. Type cup on first.");
    assert_eq!(computer.is().await, None);

    computer.on().await;
    let _stopped = fake.stop();
    computer.until_connected(false).await;
    let told = computer.cup.friends().await.unwrap_err().to_string();
    assert_eq!(told, "Astral can't be reached");
}

#[tokio::test]
async fn saying_no_in_the_browser_leaves_it_off() {
    let fake = Fake::start().await;
    fake.discord.says_no.store(true, Ordering::SeqCst);
    let computer = Computer::new(&fake.url(""));

    let told = computer.cup.on().await.unwrap_err().to_string();
    assert!(told.contains("Signing in didn't work"), "{told}");
    assert_eq!(computer.is().await, None);
}

#[tokio::test]
async fn a_sign_in_that_no_longer_works_is_replaced() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    computer.keys.save("old").unwrap();

    assert_eq!(computer.on().await, NEW);
    assert_eq!(computer.shown.load(Ordering::SeqCst), 1);
    assert_ne!(computer.keys.load().unwrap().unwrap(), "old");
}

#[tokio::test]
async fn it_comes_back_after_astral_was_away() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    computer.on().await;

    let stopped = fake.stop();
    computer.until_connected(false).await;
    assert!(computer.on().await.contains("can't be reached right now"));
    let _fake = stopped.start().await;
    computer.until_connected(true).await;
}

#[tokio::test]
async fn without_astral_it_is_not_on() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    computer.on().await;
    computer.off().await;
    let _stopped = fake.stop();

    let told = computer.cup.on().await.unwrap_err().to_string();
    assert!(told.contains("Astral can't be reached"), "{told}");
    assert_eq!(computer.is().await, None);
}

/// The cable between one computer and Astral.
struct Cable {
    address: String,
    state: watch::Sender<Is>,
}

#[derive(Clone, Copy, PartialEq)]
enum Is {
    In,
    /// Nothing passes and nobody is told, like a cable that's pulled or a PC asleep.
    Pulled,
    /// Every line over it breaks at once.
    Cut,
}

impl Cable {
    async fn to(fake: &Fake) -> Self {
        let door = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", door.local_addr().unwrap());
        let (state, is) = watch::channel(Is::In);
        let astral = fake.address;
        tokio::spawn(async move {
            while let Ok((near, _)) = door.accept().await {
                if *is.borrow() != Is::Cut
                    && let Ok(far) = TcpStream::connect(astral).await
                {
                    tokio::spawn(carry(near, far, is.clone()));
                }
            }
        });
        Self { address, state }
    }

    fn is(&self, state: Is) {
        self.state.send_replace(state);
    }
}

async fn carry(mut near: TcpStream, mut far: TcpStream, mut is: watch::Receiver<Is>) {
    loop {
        let now = *is.borrow_and_update();
        tokio::select! {
            _ = tokio::io::copy_bidirectional(&mut near, &mut far), if now == Is::In => return,
            changed = is.changed() => if changed.is_err() || *is.borrow() == Is::Cut {
                return;
            },
        }
    }
}

async fn heard<T>(program: &Program, wanted: impl Fn(Heard) -> Option<T>) -> T {
    let found = async {
        loop {
            let heard = program.hear().await.unwrap().expect("cup went off");
            if let Some(found) = wanted(heard) {
                return found;
            }
        }
    };
    let found = timeout(Duration::from_secs(30), found).await;
    found.expect("never heard it")
}

async fn lobby(program: &Program, wanted: impl Fn(&Lobby) -> bool) -> Lobby {
    let found = |heard| match heard {
        Heard::Lobby(lobby) if wanted(&lobby) => Some(lobby),
        _ => None,
    };
    heard(program, found).await
}

async fn said(program: &Program) -> String {
    let found = |heard| match heard {
        Heard::Said { what, .. } => Some(what),
        _ => None,
    };
    heard(program, found).await
}

async fn line_is(program: &Program, wanted: bool) {
    let found = |heard| match heard {
        Heard::Line { connected } if connected == wanted => Some(()),
        _ => None,
    };
    heard(program, found).await
}

fn say(what: &str) -> Play {
    let what = what.to_string();
    let (to, host) = (To::All, None);
    Play::Say(Say { to, host, what })
}

async fn opens(computer: &Computer) -> Program {
    let program = Program::open(&computer.cup.home).await.unwrap();
    program.expect("cup is off")
}

/// Anju and Kafei are friends, each with a program in the same lobby of three.
struct Playing {
    anju: Computer,
    kafei: Computer,
    cable: Cable,
    hosts: Program,
    plays: Program,
    lobby: Lobby,
}

async fn playing(fake: &Fake) -> Playing {
    let cable = Cable::to(fake).await;
    let anju = on_as(fake, "7", "Anju", &[""]).await;
    *fake.discord.who.lock().unwrap() = Some(("8".to_string(), "Kafei".to_string()));
    let kafei = Computer::new(&cable.address);
    kafei.on().await;
    let code = anju.cup.friends().await.unwrap().code;
    kafei.cup.add(&code).await.unwrap();
    anju.cup.act(Act::Accept, "Kafei").await.unwrap();

    let (hosts, plays) = (opens(&anju).await, opens(&kafei).await);
    let make = Make {
        game: "connect-four".to_string(),
        version: "6.0.0".to_string(),
        seats: 3,
        waits: 60,
        moves: true,
    };
    hosts.say(&Play::Make(make)).await.unwrap();
    let made = lobby(&hosts, |_| true).await;
    let friend = anju.cup.friends().await.unwrap().online[0].id.clone();
    hosts.say(&Play::Invite { friend }).await.unwrap();
    plays.say(&Play::Watch).await.unwrap();
    let invite = |heard| match heard {
        Heard::Yours { invites, .. } => invites.into_iter().next(),
        _ => None,
    };
    let invite = heard(&plays, invite).await;
    assert_eq!((&invite.lobby, invite.name.as_str()), (&made.id, "Anju"));
    let join = Play::Join {
        lobby: invite.lobby,
        game: invite.game,
        version: invite.version,
    };
    plays.say(&join).await.unwrap();
    lobby(&plays, |lobby| lobby.people.len() == 2).await;
    let lobby = lobby(&hosts, |lobby| lobby.people.len() == 2).await;
    Playing {
        anju,
        kafei,
        cable,
        hosts,
        plays,
        lobby,
    }
}

#[tokio::test]
async fn a_program_plays_on_after_its_line_breaks() {
    let fake = Fake::start().await;
    let all = playing(&fake).await;
    all.plays.say(&say("one")).await.unwrap();
    assert_eq!(said(&all.hosts).await, "one");

    all.cable.is(Is::Cut);
    line_is(&all.plays, false).await;
    lobby(&all.hosts, |lobby| !lobby.people[1].here).await;
    for what in ["two", "three"] {
        all.plays.say(&say(what)).await.unwrap();
        all.hosts.say(&say(&format!("host {what}"))).await.unwrap();
    }
    let running = Play::Running { host: 1, on: true };
    all.plays.say(&running).await.unwrap();
    let no = |heard| match heard {
        Heard::No { to, why } => Some((to, why)),
        _ => None,
    };
    let no = heard(&all.plays, no).await;
    assert_eq!(no, ("running".to_string(), Why::NotConnected));

    all.cable.is(Is::In);
    line_is(&all.plays, true).await;
    all.plays.say(&say("four")).await.unwrap();
    for what in ["two", "three"] {
        assert_eq!(said(&all.plays).await, format!("host {what}"));
    }
    for what in ["two", "three", "four"] {
        assert_eq!(said(&all.hosts).await, what);
    }
}

#[tokio::test]
async fn a_pulled_cable_is_noticed_and_someone_else_hosts() {
    let fake = Fake::start().await;
    let all = playing(&fake).await;
    let kafei = all.lobby.people[1].id.clone();
    let host = Play::Leave { lobby: None };
    all.hosts.say(&host).await.unwrap();
    let left = |heard| matches!(heard, Heard::Gone { why: End::Left }).then_some(());
    heard(&all.hosts, left).await;
    let now = lobby(&all.plays, |lobby| lobby.host.who == kafei).await;
    assert_eq!((now.host.number, now.people.len()), (2, 1));
    let friends = all.anju.cup.friends().await.unwrap();
    assert_eq!(
        friends.online.len(),
        1,
        "leaving a lobby isn't going offline"
    );

    all.cable.is(Is::Pulled);
    timeout(Duration::from_secs(9), line_is(&all.plays, false))
        .await
        .expect("noticed too late");
    all.cable.is(Is::Cut);
    all.cable.is(Is::In);
    line_is(&all.plays, true).await;
}

#[tokio::test]
async fn everyone_is_back_by_themselves_after_astral_starts_again() {
    let fake = Fake::start().await;
    let all = playing(&fake).await;
    let keep = Play::Keep {
        host: 1,
        version: 1,
        block: "match".to_string(),
    };
    all.hosts.say(&keep).await.unwrap();
    all.hosts.say(&say("one")).await.unwrap();
    said(&all.plays).await;
    sleep(Duration::from_millis(1500)).await;

    let stopped = fake.stop();
    for program in [&all.hosts, &all.plays] {
        line_is(program, false).await;
    }
    let _fake = stopped.start().await;
    let behind = |heard| (heard == Heard::Behind).then_some(());
    for program in [&all.hosts, &all.plays] {
        line_is(program, true).await;
        heard(program, behind).await;
    }
    let kept = |heard| match heard {
        Heard::Kept { block, .. } => Some(block),
        _ => None,
    };
    assert_eq!(heard(&all.hosts, kept).await, "match");
    let everyone = |lobby: &Lobby| lobby.people.iter().all(|one| one.here);
    lobby(&all.plays, everyone).await;
    all.hosts.say(&say("two")).await.unwrap();
    assert_eq!(said(&all.plays).await, "two");
}

#[tokio::test]
async fn closing_keeps_the_seat_and_only_leaving_gives_it_up() {
    let fake = Fake::start().await;
    let all = playing(&fake).await;
    drop(all.plays);
    lobby(&all.hosts, |lobby| !lobby.people[1].here).await;

    let plays = opens(&all.kafei).await;
    plays.say(&Play::Watch).await.unwrap();
    let mine = |heard| match heard {
        Heard::Yours { lobbies, .. } => lobbies.into_iter().next(),
        _ => None,
    };
    assert_eq!(heard(&plays, mine).await.lobby, all.lobby.id);
    let leave = Play::Leave {
        lobby: Some(all.lobby.id.clone()),
    };
    plays.say(&leave).await.unwrap();
    lobby(&all.hosts, |lobby| lobby.people.len() == 1).await;

    all.kafei.off().await;
    let end = async { while let Ok(Some(_)) = plays.hear().await {} };
    timeout(Duration::from_secs(10), end).await.unwrap();
    let none = Program::open(&all.kafei.cup.home).await.unwrap();
    assert!(none.is_none(), "a program turned cup on");
}

/// Bombers Notebook will read what `cup on` prints, so its end has to come.
#[tokio::test]
async fn whoever_reads_what_it_prints_is_not_left_waiting() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    computer.on().await;
    computer.off().await;

    let key = computer.keys.load().unwrap().unwrap();
    let mut other = Command::new(std::env::current_exe().unwrap());
    other
        .args(["--exact", "--ignored", "--nocapture", "turns_on"])
        .env("TEST_HOME", &computer.cup.home.folder)
        .env("TEST_ASTRAL", computer.cup.home.astral.as_str())
        .env("TEST_KEY", key);
    let read = tokio::task::spawn_blocking(move || other.output());
    let read = timeout(Duration::from_secs(20), read).await;
    let still_on = computer.is().await.is_some();
    // Before anything can fail: a reader left waiting would hold up the whole run.
    computer.off().await;

    assert!(read.unwrap().unwrap().unwrap().status.success());
    assert!(still_on);
}

#[tokio::test]
#[ignore = "run by the test above, as a program of its own"]
async fn turns_on() {
    let set = |name| std::env::var(name).unwrap();
    let keys = Memory(Mutex::new(Some(set("TEST_KEY"))));
    let cup = Cup {
        home: Home::new(set("TEST_HOME").into(), &set("TEST_ASTRAL")).unwrap(),
        keys: Arc::new(keys),
        program: env!("CARGO_BIN_EXE_cup").into(),
        show: Box::new(|_| panic!("asked to sign in")),
        ask: Arc::new(|_| panic!("asked something")),
        here: Arc::new(|| None),
    };
    assert_eq!(cup.on().await.unwrap(), BACK);
}
