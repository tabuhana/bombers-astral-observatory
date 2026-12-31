//! The real `cup`, with a real Astral and a pretend Discord.

pub mod computer;
#[path = "../../astral/tests/fake/mod.rs"]
pub mod fake;

use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use computer::{Cable, Computer, Is, Memory, WITHIN};
use cup::{Act, Answer, Ask, Cup, Home, Keys, Program, Screen, Stays, ask, my_page, page};
use fake::Fake;
use fake::buckets::DOT;
use serde_json::{Value, json};
use shared::{
    Chat, Do, End, Friends, Heard, LIBRARY_KEY, Lobby, LookUp, Make, Message, Near, News, Page,
    Play, SPARE_KEY, Say, Status, Thing, To, Unsent, Why,
};
use tokio::io::{AsyncWriteExt, BufReader, duplex};
use tokio::time::{sleep, timeout};

const NEW: &str = "Welcome to Bombers, Anju!";
const BACK: &str = "Welcome back, Anju!";

#[tokio::test]
async fn on_and_off() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    assert_eq!(computer.off().await, "You're already disconnected.");

    assert_eq!(computer.on().await, NEW);
    assert_eq!(computer.on().await, "You're already connected, Anju.");
    let sign = computer.cup.home.folder.join("cup.on");
    let since = fs::read_to_string(&sign).ok();
    let since = since.map(|since| since.trim().parse::<u64>().unwrap());
    assert_eq!(since.is_none(), WITHIN);
    let bye = "You're disconnected. Goodbye, Anju!";
    assert_eq!(computer.off().await, bye);
    assert!(!sign.exists());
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
    assert!(told.to_string().starts_with("There's no file at"));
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
async fn how_much_is_kept_and_who_decides_that() {
    let fake = Fake::start().await;
    let anju = on_as(&fake, "7", "Anju", &[""]).await;
    let kafei = on_as(&fake, "8", "Kafei", &[""]).await;
    let picture = Thing::called("picture").unwrap();
    let file = kafei.cup.home.folder.join("my picture.png");
    std::fs::write(&file, DOT).unwrap();
    let file = file.to_string_lossy().to_string();
    let used = kafei.cup.space().await.unwrap();
    assert_eq!(used, "You use 0 bytes of 1 GB.");
    let told = anju.cup.everyone().await.unwrap_err().to_string();
    assert_eq!(told, "Only admins can do that.");

    let code = anju.cup.friends().await.unwrap().code;
    fake.store.make_owner(&code).await.unwrap().unwrap();
    let everyone = anju.cup.everyone().await.unwrap();
    assert_eq!(
        everyone,
        "Everyone can keep 1 GB.\n\nAnju: 0 bytes, owner\nKafei: 0 bytes of 1 GB"
    );
    for (much, name, said) in [
        ("2gb", "kafei", "Kafei can keep 2 GB now."),
        ("0MB", "", "Everyone can keep 0 bytes now."),
        ("usual", "Kafei", "Kafei can keep what everyone can now."),
    ] {
        assert_eq!(anju.cup.limit(much, name).await.unwrap(), said);
    }
    let told = anju.cup.limit("lots", "Kafei").await.unwrap_err();
    assert_eq!(told.to_string(), "Type how much, like 2GB or 500MB.");
    let told = kafei.cup.fill(picture, &file).await.unwrap_err();
    assert!(told.to_string().starts_with("There's no room"), "{told}");

    let said = anju.cup.make_admin("Kafei", true).await.unwrap();
    assert_eq!(said, "Kafei is an admin now.");
    kafei.cup.fill(picture, &file).await.unwrap();
    let used = kafei.cup.space().await.unwrap();
    assert!(
        used.contains("Admins have no limit.\n  picture: "),
        "{used}"
    );
    let said = anju.cup.make_admin("Kafei", false).await.unwrap();
    assert_eq!(said, "Kafei isn't an admin anymore.");
    assert!(kafei.cup.everyone().await.is_err());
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
    assert!(!computer.cup.home.folder.join("cup.on").exists());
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
    // Bombers keeps its door open while it's off, and hangs up on whoever comes.
    let hangs_up = match Program::open(&all.kafei.cup.home).await.unwrap() {
        Some(program) => WITHIN && !matches!(program.hear().await, Ok(Some(_))),
        None => !WITHIN,
    };
    assert!(hangs_up, "a program turned cup on");
}

#[tokio::test]
async fn what_a_program_says_as_it_closes_still_goes_out() {
    let fake = Fake::start().await;
    let mut all = playing(&fake).await;
    for round in 0..10 {
        // So much waits for it that it can't be told all when it closes.
        for _ in 0..30 {
            all.hosts.say(&say(&"x".repeat(8_000))).await.unwrap();
        }
        let first = heard(&all.plays, |heard| {
            matches!(heard, Heard::Said { .. }).then_some(())
        });
        first.await;
        let words = |number| format!("{round} {number} {}", "y".repeat(500));
        for number in 0..100 {
            all.plays.say(&say(&words(number))).await.unwrap();
        }
        drop(all.plays);
        for number in 0..100 {
            assert_eq!(said(&all.hosts).await, words(number));
        }
        lobby(&all.hosts, |lobby| !lobby.people[1].here).await;

        all.plays = opens(&all.kafei).await;
        let join = Play::Join {
            lobby: all.lobby.id.clone(),
            game: "connect-four".to_string(),
            version: "6.0.0".to_string(),
        };
        all.plays.say(&join).await.unwrap();
        lobby(&all.hosts, |lobby| lobby.people[1].here).await;
    }
}

/// The rest of fetching is tested with the library, in `../../library/tests`.
#[test]
fn fetching_says_why_not_in_one_line() {
    let folder = tempfile::tempdir().unwrap();
    let went = Command::new(env!("CARGO_BIN_EXE_cup"))
        .args(["get", "fuse", "--bombers", "21", "--into"])
        .arg(folder.path().join("library"))
        .env("CUP_HOME", folder.path().join("cup"))
        .env("CUP_ASTRAL", "http://127.0.0.1:9")
        .output()
        .unwrap();
    assert_eq!(went.status.code(), Some(1));
    assert!(went.stderr.is_empty());
    let said = String::from_utf8(went.stdout).unwrap();
    assert_eq!(said.lines().count(), 1);
    assert!(said.starts_with(r#"{"now":"not","why":""#), "{said}");
}

/// Bombers' packing asks for them, and what a try is given must not fool it.
#[test]
fn it_says_which_keys_of_the_library_are_built_in() {
    let went = Command::new(env!("CARGO_BIN_EXE_cup"))
        .arg("keys")
        .env("CUP_LIBRARY_KEY", "tried")
        .env("CUP_LIBRARY_SPARE", "tried")
        .output()
        .unwrap();
    assert!(went.status.success() && went.stderr.is_empty());
    let said = String::from_utf8(went.stdout).unwrap();
    assert_eq!(said.lines().count(), 1);
    let said: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(said, json!({ "key": LIBRARY_KEY, "spare": SPARE_KEY }));
}

/// Bombers Notebook will read what `cup on` prints, so its end has to come.
#[tokio::test]
async fn whoever_reads_what_it_prints_is_not_left_waiting() {
    if WITHIN {
        return;
    }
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
        stays: Stays::Behind(env!("CARGO_BIN_EXE_cup").into()),
        show: Box::new(|_| panic!("asked to sign in")),
        ask: Arc::new(|_| panic!("asked something")),
        here: Arc::new(|| None),
    };
    assert_eq!(cup.on().await.unwrap(), BACK);
}

/// The next that isn't about a chat, a theme or a quick note.
async fn shows(screen: &mut Screen) -> Option<News> {
    loop {
        let hear = timeout(Duration::from_secs(20), screen.hear());
        match hear.await.expect("heard nothing").unwrap() {
            Some(
                News::Chats { .. }
                | News::Waiting { .. }
                | News::Direct { .. }
                | News::Themes(_)
                | News::Notes { .. },
            ) => {}
            said => return said,
        }
    }
}

async fn chats<T>(screen: &mut Screen, like: impl Fn(News) -> Option<T>) -> T {
    let hear = async {
        loop {
            let said = screen.hear().await.unwrap().expect("cup went off");
            if let Some(found) = like(said) {
                return found;
            }
        }
    };
    let hear = timeout(Duration::from_secs(20), hear);
    hear.await.expect("heard nothing like it")
}

fn message(news: News) -> Option<Message> {
    match news {
        News::Message { message, .. } => Some(message),
        _ => None,
    }
}

fn waiting(news: News) -> Option<Vec<Unsent>> {
    match news {
        News::Waiting { messages } => Some(messages),
        _ => None,
    }
}

/// None when it went.
async fn does(computer: &Computer, what: Do) -> Option<String> {
    match ask(&computer.cup.home, &Ask::Chat(what)).await.unwrap() {
        Some(Answer::Chatted(why)) => why,
        Some(Answer::Trouble(why)) => Some(why),
        other => panic!("not an answer: {other:?}"),
    }
}

async fn writes(computer: &Computer, friend: &str, mark: &str) {
    let what = Do::Write {
        friend: friend.to_string(),
        mark: mark.to_string(),
        words: format!("mask {mark}"),
        reply: None,
        file: None,
        with: None,
    };
    assert_eq!(does(computer, what).await, None);
}

async fn newest(computer: &Computer, friend: &str) -> Page {
    let look = LookUp::Page {
        friend: friend.to_string(),
        near: Near::Newest,
        many: 50,
    };
    match ask(&computer.cup.home, &Ask::ReadChat(look)).await.unwrap() {
        Some(Answer::Page(page)) => page,
        other => panic!("not a page: {other:?}"),
    }
}

fn words(page: &Page) -> Vec<&str> {
    let words = page.messages.iter().map(|one| one.words.as_deref());
    words.map(|words| words.unwrap_or("deleted")).collect()
}

#[tokio::test]
async fn messages_go_by_themselves_once_the_line_is_back() {
    let fake = Fake::start().await;
    let cable = Cable::to(&fake).await;
    let anju = on_as(&fake, "7", "Anju", &[""]).await;
    *fake.discord.who.lock().unwrap() = Some(("8".to_string(), "Kafei".to_string()));
    let kafei = Computer::new(&cable.address);
    kafei.on().await;
    let code = anju.cup.friends().await.unwrap().code;
    kafei.cup.add(&code).await.unwrap();
    anju.cup.act(Act::Accept, "Kafei").await.unwrap();
    let hers = kafei.cup.friends().await.unwrap().online[0].id.clone();
    let his = anju.cup.friends().await.unwrap().online[0].id.clone();
    let mut inn = Screen::open(&anju.cup.home).await.unwrap().unwrap();
    let mut screen = Screen::open(&kafei.cup.home).await.unwrap().unwrap();

    writes(&anju, &his, "1").await;
    let first = chats(&mut screen, message).await;
    assert_eq!(first.words.as_deref(), Some("mask 1"));
    writes(&kafei, &hers, "2").await;
    assert_eq!(chats(&mut screen, message).await.mark, "2");
    assert!(chats(&mut screen, waiting).await.is_empty());

    cable.is(Is::Cut);
    kafei.until_connected(false).await;
    for mark in ["3", "4", "5"] {
        writes(&kafei, &hers, mark).await;
    }
    let all = chats(&mut screen, |news| {
        waiting(news).filter(|all| all.len() == 3)
    })
    .await;
    assert!(all.iter().all(|one| one.why.is_none()));
    assert_eq!(words(&newest(&kafei, &hers).await), ["mask 1", "mask 2"]);
    let pins = LookUp::Pins {
        friend: hers.clone(),
    };
    let why = ask(&kafei.cup.home, &Ask::ReadChat(pins)).await.unwrap();
    let away = "Astral can't be reached.".to_string();
    assert_eq!(why, Some(Answer::Trouble(away)));
    let forget = Do::Forget {
        mark: "4".to_string(),
    };
    assert_eq!(does(&kafei, forget).await, None);
    let mut late = Screen::open(&kafei.cup.home).await.unwrap().unwrap();
    let known = |news| match news {
        News::Chats { chats, .. } => Some(chats),
        _ => None,
    };
    let known: Vec<Chat> = chats(&mut late, known).await;
    assert_eq!(known[0].last.as_ref().unwrap().mark, "2");
    assert_eq!(chats(&mut late, waiting).await.len(), 2);

    writes(&anju, &his, "6").await;
    let mask_6 = |news| message(news).filter(|one| one.mark == "6");
    chats(&mut inn, mask_6).await;
    cable.is(Is::In);
    chats(&mut screen, |news| waiting(news).filter(Vec::is_empty)).await;
    let page = newest(&anju, &his).await;
    assert_eq!(
        words(&page),
        ["mask 1", "mask 2", "mask 6", "mask 3", "mask 5"]
    );
    assert_eq!(newest(&kafei, &hers).await, page);
}

#[tokio::test]
async fn a_picture_goes_along_even_when_it_is_deleted_here_meanwhile() {
    let fake = Fake::start().await;
    let anju = on_as(&fake, "7", "Anju", &[""]).await;
    let kafei = on_as(&fake, "8", "Kafei", &[""]).await;
    let code = anju.cup.friends().await.unwrap().code;
    kafei.cup.add(&code).await.unwrap();
    anju.cup.act(Act::Accept, "Kafei").await.unwrap();
    let hers = kafei.cup.friends().await.unwrap().online[0].id.clone();
    let his = anju.cup.friends().await.unwrap().online[0].id.clone();
    let mut inn = Screen::open(&anju.cup.home).await.unwrap().unwrap();
    let mut screen = Screen::open(&kafei.cup.home).await.unwrap().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("mask.png");
    let share = |mark: &str, file: &Path| Do::Write {
        friend: hers.clone(),
        mark: mark.to_string(),
        words: String::new(),
        reply: None,
        file: Some(file.to_path_buf()),
        with: None,
    };
    let why = does(&kafei, share("0", &file)).await.unwrap();
    assert!(why.starts_with("There's no file at"), "{why}");

    std::fs::write(&file, DOT).unwrap();
    fake.bucket.down.store(true, Ordering::SeqCst);
    assert_eq!(does(&kafei, share("1", &file)).await, None);
    std::fs::remove_file(&file).unwrap();
    let refused = |news| waiting(news).filter(|all| all.iter().any(|one| one.why.is_some()));
    let all = chats(&mut screen, refused).await;
    let away = "Astral can't take files right now. Try again later.";
    assert_eq!(all[0].why.as_deref(), Some(away));
    let copy = all[0].file.clone().unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), DOT);

    fake.bucket.down.store(false, Ordering::SeqCst);
    let mark = "1".to_string();
    assert_eq!(does(&kafei, Do::Again { mark }).await, None);
    writes(&kafei, &hers, "2").await;
    let first = chats(&mut inn, message).await;
    assert_eq!(chats(&mut inn, message).await.mark, "2");
    chats(&mut screen, |news| waiting(news).filter(Vec::is_empty)).await;
    assert!(!copy.exists());

    let his_id = his.clone();
    let see = Ask::SeeInChat {
        friend: his,
        version: first.picture.unwrap().version,
        to: file.clone(),
    };
    let seen = ask(&anju.cup.home, &see).await.unwrap();
    assert_eq!(seen, Some(Answer::Seen(true)));
    assert!(std::fs::read(&file).unwrap().starts_with(b"\x89PNG"));

    let letter = folder.path().join("letter.txt");
    std::fs::write(&letter, "To Kafei").unwrap();
    assert_eq!(does(&kafei, share("3", &letter)).await, None);
    let with_file = |news| message(news).and_then(|one| one.file);
    let there = chats(&mut inn, with_file).await;
    assert_eq!((there.name.as_str(), there.size), ("letter.txt", 8));
    let save = Ask::SaveFromChat {
        friend: his_id,
        version: there.version,
        name: there.name,
        folder: folder.path().to_path_buf(),
    };
    let saved = ask(&anju.cup.home, &save).await.unwrap();
    let place = folder.path().join("letter (2).txt");
    assert_eq!(saved, Some(Answer::Saved(Some(place.clone()))));
    assert_eq!(std::fs::read_to_string(place).unwrap(), "To Kafei");
}

#[tokio::test]
async fn what_could_not_be_sent_waits_even_after_cup_was_off() {
    let fake = Fake::start().await;
    let kafei = on_as(&fake, "8", "Kafei", &["", ""]).await;
    let mut screen = Screen::open(&kafei.cup.home).await.unwrap().unwrap();
    writes(&kafei, "nobody", "1").await;
    let refused = |news| waiting(news).filter(|all| all.iter().any(|one| one.why.is_some()));
    let all = chats(&mut screen, refused).await;
    assert_eq!(all[0].why.as_deref(), Some("You can't write to them."));

    kafei.off().await;
    kafei.on().await;
    let mut screen = Screen::open(&kafei.cup.home).await.unwrap().unwrap();
    assert_eq!(chats(&mut screen, waiting).await, all);
    let mark = "1".to_string();
    assert_eq!(does(&kafei, Do::Again { mark }).await, None);
    let trying = |news| waiting(news).filter(|all| all[0].why.is_none());
    chats(&mut screen, trying).await;
    chats(&mut screen, refused).await;
    let mark = "1".to_string();
    assert_eq!(does(&kafei, Do::Forget { mark }).await, None);
    assert!(chats(&mut screen, waiting).await.is_empty());

    writes(&kafei, "nobody", "2").await;
    chats(&mut screen, refused).await;
    kafei.off().await;
    *kafei.keys.0.lock().unwrap() = None;
    *fake.discord.who.lock().unwrap() = Some(("7".to_string(), "Anju".to_string()));
    kafei.on().await;
    let mut screen = Screen::open(&kafei.cup.home).await.unwrap().unwrap();
    let left = chats(&mut screen, waiting).await;
    assert!(left.is_empty(), "somebody else can read it");
}

async fn list(screen: &mut Screen) -> Friends {
    match shows(screen).await {
        Some(News::Friends(friends)) => friends,
        other => panic!("not a list: {other:?}"),
    }
}

#[tokio::test]
async fn a_screen_hears_of_friends_and_of_the_line() {
    let fake = Fake::start().await;
    let cable = Cable::to(&fake).await;
    let anju = on_as(&fake, "7", "Anju", &[""]).await;
    *fake.discord.who.lock().unwrap() = Some(("8".to_string(), "Kafei".to_string()));
    let kafei = Computer::new(&cable.address);
    kafei.on().await;
    let open = async || Screen::open(&kafei.cup.home).await.unwrap().unwrap();
    let line = |connected| Some(News::Line { connected });

    let mut screen = open().await;
    assert_eq!(shows(&mut screen).await, line(true));
    assert!(list(&mut screen).await.asking.is_empty());
    let code = kafei.cup.friends().await.unwrap().code;
    anju.cup.add(&code).await.unwrap();
    assert_eq!(list(&mut screen).await.asking[0].name, "Anju");
    kafei.cup.act(Act::Accept, "Anju").await.unwrap();
    assert_eq!(list(&mut screen).await.online[0].name, "Anju");
    let mut second = open().await;
    assert_eq!(shows(&mut second).await, line(true));
    let of = list(&mut second).await.online[0].id.clone();
    drop(second);
    let about = Thing::called("about").unwrap();
    anju.cup.fill(about, "Innkeeper").await.unwrap();
    assert_eq!(shows(&mut screen).await, Some(News::Profile { of }));

    cable.is(Is::Cut);
    assert_eq!(shows(&mut screen).await, line(false));
    anju.off().await;
    let mut late = open().await;
    assert_eq!(shows(&mut late).await, line(false));
    assert_eq!(
        list(&mut late).await.online[0].name,
        "Anju",
        "the last known"
    );
    cable.is(Is::In);
    for screen in [&mut screen, &mut late] {
        assert_eq!(shows(screen).await, line(true));
        assert_eq!(list(screen).await.offline[0].name, "Anju");
    }

    kafei.off().await;
    assert_eq!(shows(&mut screen).await, None);
    if let Some(mut screen) = Screen::open(&kafei.cup.home).await.unwrap() {
        assert!(WITHIN && screen.hear().await.unwrap().is_none());
    }
}

#[tokio::test]
async fn a_screen_that_reads_nothing_keeps_nobody_waiting() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    computer.on().await;
    let open = async || Screen::open(&computer.cup.home).await.unwrap().unwrap();
    let mut asleep = [open().await, open().await, open().await];
    let mut screen = open().await;
    assert_eq!(
        shows(&mut screen).await,
        Some(News::Line { connected: true })
    );
    list(&mut screen).await;

    computer.off().await;
    assert_eq!(shows(&mut screen).await, None);
    // What was said before that is still there for whoever wakes up.
    for screen in &mut asleep {
        assert_eq!(shows(screen).await, Some(News::Line { connected: true }));
        while shows(screen).await.is_some() {}
    }
}

/// What a screen is told while `cup` turns on, and whether it did. It answers each
/// question with the next of `picks`, and closes when there is none.
async fn signs_in(computer: &Computer, picks: &[Value]) -> (Vec<Value>, bool) {
    turns_on_for(computer, picks, true, None).await
}

async fn turns_on_for(
    computer: &Computer,
    picks: &[Value],
    signs_in: bool,
    with: Option<u32>,
) -> (Vec<Value>, bool) {
    let (mut types, hears) = duplex(1024);
    let (sends, mut told) = tokio::sync::mpsc::unbounded_channel();
    let says = move |line: String| sends.send(line).unwrap();
    let cup = computer.cup.clone();
    let on = async move {
        cup.on_in_lines(BufReader::new(hears), &says, signs_in, with)
            .await
    };
    let screen = async move {
        let (mut all, mut picks) = (Vec::new(), picks.iter());
        while let Some(line) = told.recv().await {
            let line: Value = serde_json::from_str(&line).unwrap();
            let asks = line["now"] == "name";
            all.push(line);
            if asks {
                let Some(pick) = picks.next() else {
                    drop(types);
                    return all;
                };
                types
                    .write_all(format!("{pick}\n").as_bytes())
                    .await
                    .unwrap();
            }
        }
        all
    };
    let both = async { tokio::join!(screen, on) };
    timeout(Duration::from_secs(20), both).await.unwrap()
}

#[tokio::test]
async fn signing_in_from_a_screen() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    let out = json!({"now": "not", "why": "signed-out", "text": "You aren't signed in."});
    assert_eq!(
        turns_on_for(&computer, &[], false, None).await,
        (vec![out], false)
    );
    computer.keys.save("old").unwrap();
    let out = json!({"now": "not", "why": "ran-out", "text": "Your sign-in has run out."});
    assert_eq!(
        turns_on_for(&computer, &[], false, None).await,
        (vec![out], false)
    );
    let (told, on) = signs_in(&computer, &[]).await;
    assert!(!on, "on without a name");
    assert_eq!(told.last().unwrap()["now"], "name");
    assert_eq!(computer.is().await, None);

    let picks = [
        json!({"name": "A"}),
        json!("?"),
        json!({"name": "Innkeeper"}),
    ];
    let (told, on) = signs_in(&computer, &picks).await;
    assert!(on);
    assert_eq!(told[0]["now"], "browser");
    let page = told[0]["address"].as_str().unwrap();
    assert!(page.starts_with(&fake.url("/sign-in")), "{page}");
    let first = json!({"now": "name", "suggested": "Anju", "why": null});
    assert_eq!(told[1], first);
    for again in &told[2..4] {
        assert_eq!(again["why"], "A name has 3 to 32 characters.");
    }
    assert_eq!(
        told[4],
        json!({"now": "on", "name": "Innkeeper", "new": true})
    );

    let already = [json!({"now": "on", "name": "Innkeeper", "new": false})];
    assert_eq!(signs_in(&computer, &[]).await, (already.to_vec(), true));
    computer.off().await;
    let quiet = turns_on_for(&computer, &[], false, None).await;
    assert_eq!(quiet, (already.to_vec(), true));
}

/// Stands in for Bombers: a program that is open until it's ended.
struct Open(Child);

impl Open {
    fn new() -> Self {
        // It waits for a key that never comes.
        let mut program = Command::new(env!("CARGO_BIN_EXE_cup"));
        program.arg("stay").stdin(Stdio::piped());
        Self(
            program
                .env("CUP_HOME", std::env::temp_dir())
                .spawn()
                .unwrap(),
        )
    }

    /// As if it crashed.
    fn end(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn goes_with(computer: &Computer) -> Option<u32> {
    match computer.is().await {
        Some(Answer::On { with, .. }) => with,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn it_goes_off_with_the_program_it_was_turned_on_for() {
    if WITHIN {
        return;
    }
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    computer.on().await;
    computer.off().await;
    let on = vec![json!({"now": "on", "name": "Anju", "new": false})];

    let (mut bombers, other) = (Open::new(), Open::new());
    let id = bombers.0.id();
    for with in [id, other.0.id()] {
        let went = turns_on_for(&computer, &[], false, Some(with)).await;
        assert_eq!(went, (on.clone(), true));
        assert_eq!(goes_with(&computer).await, Some(id), "taken over");
    }
    for _ in 0..5 {
        let mut screen = Screen::open(&computer.cup.home).await.unwrap().unwrap();
        bombers.end();
        while shows(&mut screen).await.is_some() {}

        // Opened again before the last one has said its goodbye.
        bombers = Open::new();
        let id = bombers.0.id();
        let went = turns_on_for(&computer, &[], false, Some(id)).await;
        assert_eq!(went, (on.clone(), true));
        assert_eq!(goes_with(&computer).await, Some(id));
    }
    bombers.end();
    let sign = computer.cup.home.folder.join("cup.on");
    let off = async {
        while computer.is().await.is_some() || sign.exists() {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(5), off).await.unwrap();
}

#[tokio::test]
async fn it_does_not_come_on_for_a_program_that_has_ended() {
    if WITHIN {
        return;
    }
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    computer.on().await;
    computer.off().await;

    let mut bombers = Open::new();
    bombers.end();
    let id = bombers.0.id();
    let (told, on) = turns_on_for(&computer, &[], false, Some(id)).await;
    assert!(!on);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["why"], "failed", "{told:?}");
    assert_eq!(computer.is().await, None);
}

#[tokio::test]
async fn one_turned_on_by_hand_stays_when_bombers_closes() {
    if WITHIN {
        return;
    }
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    computer.on().await;

    for by_hand_first in [true, false] {
        let mut bombers = Open::new();
        let id = Some(bombers.0.id());
        assert!(turns_on_for(&computer, &[], false, id).await.1);
        if !by_hand_first {
            assert_eq!(goes_with(&computer).await, id);
            assert!(turns_on_for(&computer, &[], false, None).await.1);
            assert_eq!(goes_with(&computer).await, id, "only typing it does that");
            let said = computer.on().await;
            assert_eq!(said, "You're already connected, Anju.");
        }
        assert_eq!(goes_with(&computer).await, None);
        bombers.end();
        sleep(Duration::from_millis(500)).await;
        assert_eq!(goes_with(&computer).await, None);
        computer.off().await;
    }
}

#[tokio::test]
async fn a_screen_is_told_why_signing_in_did_not_work() {
    let fake = Fake::start().await;
    let computer = Computer::new(&fake.url(""));
    fake.discord.says_no.store(true, Ordering::SeqCst);
    let (told, on) = signs_in(&computer, &[]).await;
    assert!(!on);
    let no = json!({"now": "not", "why": "turned-down", "text": "Signing in didn't work."});
    assert_eq!(told.last().unwrap(), &no);

    fake.discord.says_no.store(false, Ordering::SeqCst);
    computer.on().await;
    computer.off().await;
    let _stopped = fake.stop();
    let away = json!({"now": "not", "why": "no-astral", "text": "Astral can't be reached."});
    assert_eq!(signs_in(&computer, &[]).await, (vec![away], false));
}
