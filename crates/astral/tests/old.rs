//! The copy of today's server, with made-up people. Both sides change things between runs.

mod fake;
mod there;

use std::fs;
use std::path::Path;

use astral::Store;
use astral::old::{Numbers, State};
use fake::Fake;
use fake::buckets::DOT;
use reqwest::Client;
use shared::{Change, Do, FromAstral, OLD, Old, PROFILE, Status};
use there::{DAY, Here, There, account, picture};

/// What anyone hears, without a key.
async fn copied(fake: &Fake) -> bool {
    let answer = Client::new().get(fake.url(OLD)).send().await.unwrap();
    answer.json::<Old>().await.unwrap().copied
}

/// Whether nothing is left to do.
async fn is_quiet(there: &There, fake: &Fake) {
    let (numbers, came) = there.run(fake).await;
    assert_eq!((numbers, came), (Numbers::default(), Vec::new()));
}

#[tokio::test]
async fn everybody_comes_with_their_friends_and_chats() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    there.person("anju").birthday = Some("03-14".to_string());
    there.person("anju").timezone = Some("Asia/Tokyo".to_string());
    there.person("cremia").discord = None;
    there.are("anju", "cremia", State::Pending, "cremia");
    there.are("cremia", "kafei", State::Blocked, "kafei");
    let first = there.write("anju", "kafei", "The mask is ready");
    let answer = there.write("kafei", "anju", "Thank you <@anju> and <@nobody> <@");
    there.change(&answer, |one| {
        one.answers = Some(first.clone());
        one.pinned = true;
        one.reactions = vec![("👍".into(), "anju".into()), ("👍".into(), "kafei".into())];
    });
    // Changed after it was answered, so it's told of last.
    there.edits(&first, "The mask is done");
    let gone = there.write("kafei", "anju", "Never mind");
    there.deletes(&gone);
    there.reads("anju", "kafei", &answer);
    there.write("cremia", "kafei", "Milk?");

    let (numbers, _) = there.run(&fake).await;
    let wanted = Numbers {
        new_people: 3,
        without_discord: 1,
        friends: 1,
        requests: 1,
        blocks: 1,
        messages: 3,
        ..Default::default()
    };
    assert_eq!(numbers, wanted);
    is_quiet(&there, &fake).await;

    // Whoever signs in has it all, and is asked for no name.
    let mut anju = Here::new(&fake, "anju").await;
    assert_eq!(anju.me.name, "anju");
    let friends = anju.friends(&fake).await;
    assert_eq!(friends.code, "0000-0000-0000-0001");
    assert_eq!(
        (friends.offline[0].name.as_str(), friends.offline[0].since),
        ("kafei", 7)
    );
    assert_eq!(friends.asking[0].name, "cremia");
    // How the old client knows who they are. Only a friend's code is told.
    assert_eq!(friends.old.as_deref(), Some("anju"));
    let kafei = &friends.offline[0];
    let there_too = (kafei.old.as_deref(), kafei.code.as_deref());
    assert_eq!(there_too, (Some("kafei"), Some("0000-0000-0000-0002")));
    let cremia = &friends.asking[0];
    assert_eq!(
        (cremia.old.as_deref(), cremia.code.as_deref()),
        (Some("cremia"), None)
    );
    let profile = [
        ("birthday", "03-14", false),
        ("timezone", "Asia/Tokyo", false),
    ];
    let profile = profile.map(|(what, text, shown)| (what.into(), text.into(), shown));
    assert_eq!(anju.profile(&fake).await, profile);

    let kafei = account(&fake, "kafei").await;
    let page = anju.page(&kafei).await;
    assert_eq!(page.len(), 2);
    assert_eq!((page[0].at, page[0].edited), (DAY as u64, true));
    assert_eq!(page[0].words.as_deref(), Some("The mask is done"));
    let thanks = "Thank you @anju and <@nobody> <@";
    assert_eq!(page[1].words.as_deref(), Some(thanks));
    assert_eq!(page[1].reply.as_ref().unwrap().at, page[0].at);
    assert!(page[1].pinned && page[1].reactions[0].by.len() == 2);
    assert_eq!(anju.new_from(&fake, &kafei).await, 0);

    // Kafei blocked Cremia there.
    let kafei = Here::new(&fake, "kafei").await;
    assert_eq!(kafei.names(&fake).await, ["anju"]);
    assert_eq!(kafei.friends(&fake).await.blocked[0].name, "cremia");
}

#[tokio::test]
async fn whoever_was_here_keeps_what_they_have() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    there.person("anju").name = "Anju of old".to_string();
    there.person("anju").birthday = Some("03-14".to_string());
    there.person("anju").picture = picture(50.0);
    there.puts("users", "anju", "avatar", DOT);
    let mut anju = Here::new(&fake, "anju").await;
    let birthday = serde_json::json!({ "do": "fill", "what": "birthday", "text": "01-01" });
    let filled = Client::new().post(fake.url(PROFILE)).json(&birthday);
    let filled = filled.bearer_auth(&anju.key).send().await.unwrap();
    assert!(filled.status().is_success());

    let (numbers, _) = there.run(&fake).await;
    assert_eq!((numbers.new_people, numbers.known_people), (2, 1));
    assert_eq!(numbers.pictures, 1);
    is_quiet(&there, &fake).await;

    // Their old code comes back, and what was empty is filled.
    assert_eq!(anju.friends(&fake).await.code, "0000-0000-0000-0001");
    assert_eq!(account(&fake, "anju").await.name, "anju");
    let profile = anju.profile(&fake).await;
    assert_eq!(profile[0], ("birthday".into(), "01-01".into(), false));
    assert!(profile[1].0 == "picture" && profile[1].2);

    // From then on nothing of the old profile is followed.
    there.person("anju").birthday = None;
    there.person("anju").picture = picture(20.0);
    is_quiet(&there, &fake).await;
    assert_eq!(anju.profile(&fake).await, profile);
    let kafei = account(&fake, "kafei").await;
    anju.writes(&kafei, "Hello?").await;
    assert_eq!(anju.words(&kafei).await, ["Hello?"]);
}

#[tokio::test]
async fn an_account_that_waits_follows_until_somebody_signs_in() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    there.person("kafei").picture = picture(50.0);
    there.person("kafei").hidden = true;
    there.puts("users", "kafei", "avatar", DOT);
    there.run(&fake).await;
    assert_eq!(fake.bucket.names().len(), 1);

    there.person("kafei").name = "Kafei Dotour".to_string();
    there.person("kafei").picture = picture(10.0);
    there.person("kafei").hidden = false;
    let (numbers, came) = there.run(&fake).await;
    assert_eq!((numbers.pictures, came.len()), (1, 2));
    is_quiet(&there, &fake).await;
    let kafei = Here::new(&fake, "kafei").await;
    assert_eq!(kafei.me.name, "Kafei Dotour");
    let profile = kafei.profile(&fake).await;
    assert!(profile.len() == 1 && profile[0].2);

    there.person("kafei").name = "Somebody".to_string();
    there.person("kafei").picture = None;
    is_quiet(&there, &fake).await;
    assert_eq!(account(&fake, "kafei").await.name, "Kafei Dotour");
    assert_eq!(kafei.profile(&fake).await, profile);
}

#[tokio::test]
async fn only_what_changed_there_counts() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    let one = there.write("anju", "kafei", "one");
    let two = there.write("anju", "kafei", "two");
    let three = there.write("anju", "kafei", "three");
    there.change(&one, |one| {
        one.reactions = vec![("👍".into(), "kafei".into())]
    });
    there.run(&fake).await;
    let mut anju = Here::new(&fake, "anju").await;
    let kafei = account(&fake, "kafei").await;
    let at: Vec<u64> = anju.page(&kafei).await.iter().map(|one| one.at).collect();

    // On Astral: another reaction, a pin, a deleted one, and one friend less.
    let friend = kafei.id.clone();
    let emoji = "🎂".to_string();
    let react = Do::React {
        friend,
        at: at[0],
        emoji,
        on: true,
    };
    anju.does(react).await;
    let friend = kafei.id.clone();
    anju.does(Do::Pin {
        friend,
        at: at[1],
        on: true,
    })
    .await;
    let friend = kafei.id.clone();
    anju.does(Do::Delete { friend, at: at[2] }).await;
    let id = account(&fake, "cremia").await.id;
    anju.changes(&fake, Change::Remove { id }).await;
    is_quiet(&there, &fake).await;
    assert_eq!(anju.names(&fake).await, ["kafei"]);

    // On the old one: the first reaction is taken back, one is edited, and so is the one
    // that is gone here.
    there.change(&one, |one| one.reactions.clear());
    there.edits(&two, "two and a half");
    there.edits(&three, "back again?");
    let (numbers, came) = there.run(&fake).await;
    assert_eq!((numbers.changed, came.len()), (2, 2));
    is_quiet(&there, &fake).await;
    let page = anju.page(&kafei).await;
    assert_eq!(page[0].reactions.len(), 1);
    assert_eq!(page[0].reactions[0].emoji, "🎂");
    assert_eq!(page[1].words.as_deref(), Some("two and a half"));
    assert!(page[1].pinned && page[1].edited && page[2].words.is_none());

    // Taking back your own words there takes them back here.
    there.deletes(&two);
    assert_eq!(there.run(&fake).await.0.deleted, 1);
    is_quiet(&there, &fake).await;
    assert_eq!(anju.words(&kafei).await, ["one", "deleted", "deleted"]);
}

#[tokio::test]
async fn a_message_from_there_is_heard_at_once_and_stands_at_the_end() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    there.write("kafei", "anju", "long ago");
    there.run(&fake).await;
    let mut anju = Here::new(&fake, "anju").await;
    let kafei = account(&fake, "kafei").await;
    assert_eq!(anju.new_from(&fake, &kafei).await, 1);
    anju.writes(&kafei, "I'm on Astral now").await;
    assert_eq!(anju.new_from(&fake, &kafei).await, 0);

    there.write("kafei", "anju", "I'm not");
    anju.heard.clear();
    assert_eq!(there.run(&fake).await.0.messages, 1);
    let words = anju.words(&kafei).await;
    assert_eq!(words, ["long ago", "I'm on Astral now", "I'm not"]);
    let heard = anju.heard.iter().any(|said| {
        matches!(said, FromAstral::Message { friend, message }
            if *friend == kafei.id && message.words.as_deref() == Some("I'm not"))
    });
    assert!(heard);
    assert_eq!(anju.new_from(&fake, &kafei).await, 1);

    // Read on a computer that still has the old one.
    let last = there.messages.last().unwrap().id.clone();
    there.reads("anju", "kafei", &last);
    let (_, came) = there.run(&fake).await;
    assert_eq!(came.len(), 1);
    assert_eq!(anju.new_from(&fake, &kafei).await, 0);
    is_quiet(&there, &fake).await;
}

#[tokio::test]
async fn friendships_follow_what_happens_there() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    there.joins("sakon", 4);
    there.are("anju", "sakon", State::Pending, "sakon");
    there.run(&fake).await;
    let anju = Here::new(&fake, "anju").await;
    assert_eq!(anju.names(&fake).await, ["cremia", "kafei"]);

    there.are("anju", "sakon", State::Accepted, "sakon");
    there.are_nothing("anju", "cremia");
    there.are("anju", "kafei", State::Blocked, "kafei");
    let (numbers, came) = there.run(&fake).await;
    assert_eq!((numbers.friends, numbers.blocks, numbers.undone), (1, 1, 1));
    assert_eq!(came.len(), 3);
    is_quiet(&there, &fake).await;
    assert_eq!(anju.names(&fake).await, ["sakon"]);
    let friends = anju.friends(&fake).await;
    assert!(friends.asking.is_empty() && friends.blocked.is_empty());

    // The block is taken back there, and Anju blocks somebody here.
    there.are_nothing("anju", "kafei");
    let id = account(&fake, "sakon").await.id;
    anju.changes(&fake, Change::Block { id }).await;
    there.run(&fake).await;
    there.are("anju", "kafei", State::Accepted, "anju");
    there.are_nothing("anju", "sakon");
    there.run(&fake).await;
    there.are("anju", "sakon", State::Pending, "sakon");
    there.run(&fake).await;
    is_quiet(&there, &fake).await;
    assert_eq!(anju.names(&fake).await, ["kafei"]);
    let friends = anju.friends(&fake).await;
    assert_eq!(friends.blocked[0].name, "sakon");
    assert!(friends.asking.is_empty());
}

#[tokio::test]
async fn friends_again_on_astral_stay_friends() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    there.run(&fake).await;
    let anju = Here::new(&fake, "anju").await;
    let kafei = Here::new(&fake, "kafei").await;
    let id = kafei.me.id.clone();
    anju.changes(&fake, Change::Remove { id }).await;
    // It counts in seconds.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    for (one, other) in [(&anju, &kafei), (&kafei, &anju)] {
        let code = other.friends(&fake).await.code;
        one.changes(&fake, Change::Add { code }).await;
    }
    // Their client told the old server of the first, and not yet of the second.
    there.are_nothing("anju", "kafei");
    there.run(&fake).await;
    assert_eq!(anju.names(&fake).await, ["cremia", "kafei"]);
}

#[tokio::test]
async fn pictures_come_along_and_one_that_is_lost_says_so() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    let shown = there.write("anju", "kafei", "");
    let lost = there.write("anju", "kafei", "Look at this");
    let empty = there.write("anju", "kafei", "");
    for id in [&shown, &lost, &empty] {
        there.change(id, |message| message.picture = true);
    }
    there.puts("messages", &shown, "image", DOT);
    there.puts("messages", &empty, "image", b"not a picture");
    let (numbers, _) = there.run(&fake).await;
    assert_eq!((numbers.messages, numbers.pictures), (2, 1));
    assert_eq!(numbers.lost_pictures, 2);

    let mut anju = Here::new(&fake, "anju").await;
    let kafei = account(&fake, "kafei").await;
    let page = anju.page(&kafei).await;
    assert_eq!(page.len(), 2);
    let picture = page[0].picture.as_ref().unwrap();
    assert_eq!((picture.wide, picture.high), (1, 1));
    assert_eq!(page[1].words.as_deref(), Some("Look at this"));
    let files = fake.bucket.names();
    let wanted = format!("messages/{}/{}", anju.me.id, picture.version);
    assert_eq!(files, [wanted]);
    is_quiet(&there, &fake).await;
}

#[tokio::test]
async fn a_run_that_breaks_off_goes_on_where_it_was() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    for number in 0..150 {
        there.write("anju", "kafei", &number.to_string());
    }
    there.change("m120", |message| message.picture = true);
    there.puts("messages", "m120", "image", DOT);
    fake.bucket
        .down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(there.tries(&fake).await.is_err());
    let before = fake.store.old_before().await.unwrap();
    assert!(before.upto == 100 && !before.whole);
    assert!(!copied(&fake).await);

    fake.bucket
        .down
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(there.run(&fake).await.0.messages, 50);
    assert!(copied(&fake).await);
    is_quiet(&there, &fake).await;

    // Once it was all here it stays so, also when a later run breaks off.
    let more = there.write("kafei", "anju", "One more");
    there.change(&more, |message| message.picture = true);
    there.puts("messages", &more, "image", DOT);
    let down = &fake.bucket.down;
    down.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(there.tries(&fake).await.is_err());
    assert!(copied(&fake).await);
    there.messages.pop();
    let mut anju = Here::new(&fake, "anju").await;
    let kafei = account(&fake, "kafei").await;
    let page = anju.page(&kafei).await;
    assert_eq!(page.len(), 150);
    assert!(
        page.iter()
            .zip(&there.messages)
            .all(|(new, old)| new.at == old.at as u64)
    );
}

#[tokio::test]
async fn a_server_that_lost_something_changes_nothing() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    for number in 4..9 {
        there.joins(&format!("guest{number}"), number);
        there.are("anju", &format!("guest{number}"), State::Accepted, "anju");
    }
    there.write("anju", "kafei", "hello");
    there.run(&fake).await;
    let anju = Here::new(&fake, "anju").await;
    let everybody = anju.names(&fake).await;

    let all = there.people.clone();
    there.people.truncate(3);
    assert!(there.tries(&fake).await.is_err());
    there.people.clear();
    assert!(there.tries(&fake).await.is_err());
    there.people = all;
    let pairs = std::mem::take(&mut there.pairs);
    assert!(there.tries(&fake).await.is_err());
    there.pairs = pairs;
    let mut behind = there.says(0);
    behind.counter = 0;
    assert!(
        there
            .brings(&fake, &fake.store, behind, true)
            .await
            .is_err()
    );

    assert_eq!(anju.names(&fake).await, everybody);
    is_quiet(&there, &fake).await;
}

#[tokio::test]
async fn a_deleted_account_goes_unless_somebody_is_in_it() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    there.write("cremia", "anju", "Milk?");
    there.write("kafei", "anju", "Hello");
    there.person("cremia").picture = picture(50.0);
    there.puts("users", "cremia", "avatar", DOT);
    there.run(&fake).await;
    let anju = Here::new(&fake, "anju").await;
    let _kafei = Here::new(&fake, "kafei").await;

    there.people.truncate(1);
    there.pairs.clear();
    there.messages.clear();
    let mut left = there.run(&fake).await.0.left;
    for _ in 0..50 {
        if left > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        left = there.run(&fake).await.0.left;
    }
    assert_eq!(left, 1);
    let cremia = fake.store.find("cremia's Discord".to_string());
    assert_eq!(cremia.await.unwrap(), None);
    assert!(fake.bucket.names().is_empty());
    assert_eq!(anju.names(&fake).await, ["kafei"]);
    is_quiet(&there, &fake).await;
}

#[tokio::test]
async fn somebody_is_away_when_nobody_is_at_any_of_their_computers() {
    let (there, fake) = (There::new(), Fake::start().await);
    there.run(&fake).await;
    let mut anju = Here::new(&fake, "anju").await;
    let mut other = Here::new(&fake, "anju").await;
    let mut kafei = Here::new(&fake, "kafei").await;

    assert_eq!(anju.idle(&fake, true, &kafei).await, Some(Status::Online));
    assert_eq!(other.idle(&fake, true, &kafei).await, Some(Status::Away));
    assert_eq!(anju.idle(&fake, false, &kafei).await, Some(Status::Online));
    assert_eq!(anju.idle(&fake, true, &kafei).await, Some(Status::Away));
    kafei.page(&anju.me).await;
    let heard = kafei.heard.iter().any(|said| {
        matches!(said, FromAstral::Friends(friends)
            if friends.online.iter().any(|one| one.status == Some(Status::Away)))
    });
    assert!(heard);
}

#[tokio::test]
async fn looking_changes_nothing() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    let shown = there.write("anju", "kafei", "Look");
    there.change(&shown, |message| message.picture = true);
    there.puts("messages", &shown, "image", DOT);

    let beside = tempfile::tempdir().unwrap();
    let file = beside.path().join("astral.db");
    fake.store.copied_to(&file).await.unwrap();
    let copy = Store::open(beside.path()).unwrap();
    let looked = there.brings(&fake, &copy, there.says(0), false).await;
    let looked = looked.unwrap().0;
    assert!(!copied(&fake).await);
    assert!(fake.bucket.names().is_empty());
    let nobody = fake.store.find("anju's Discord".to_string());
    assert_eq!(nobody.await.unwrap(), None);
    assert_eq!(there.run(&fake).await.0, looked);
}

#[tokio::test]
async fn nothing_that_was_said_is_on_the_disk() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    let one = there.write("anju", "kafei", "a secret wedding");
    there.change(&one, |one| {
        one.reactions = vec![("🎂".into(), "kafei".into())]
    });
    there.run(&fake).await;
    let has = |file: &Path, what: &[u8]| {
        let beside = file.with_extension("db-wal");
        let all = [fs::read(file).unwrap(), fs::read(beside).unwrap()].concat();
        all.windows(what.len()).any(|part| part == what)
    };
    let file = fake.file();
    assert!(has(&file, b"kafei"));
    assert!(!has(&file, b"wedding") && !has(&file, "🎂".as_bytes()));
}

/// The run is a program of its own on the VPS.
#[cfg(unix)]
#[tokio::test]
async fn the_astral_that_is_on_hears_of_a_run() {
    let (mut there, fake) = (There::new(), Fake::start().await);
    there.run(&fake).await;
    let mut anju = Here::new(&fake, "anju").await;
    let kafei = account(&fake, "kafei").await;
    let data = fake.file().parent().unwrap().to_path_buf();
    // Nobody is there to hear it yet.
    astral::old::say(&data, &[]).await.unwrap();
    // One that was killed leaves its door behind.
    drop(std::os::unix::net::UnixDatagram::bind(data.join("old.door")).unwrap());
    let nobody = astral::old::Came::Person {
        person: kafei.id.clone(),
    };
    astral::old::say(&data, &[nobody]).await.unwrap();

    let hears = {
        let (astral, data) = (fake.astral.clone(), data.clone());
        tokio::spawn(async move { astral::old::keep_hearing(astral, &data).await })
    };
    there.write("kafei", "anju", "Are you there?");
    let after = fake.store.old_before().await.unwrap().upto;
    let went = there.quietly(&fake, &fake.store, there.says(after), true);
    let (_, came) = went.await.unwrap();
    let said = |here: &Here| {
        here.heard
            .iter()
            .any(|said| matches!(said, FromAstral::Message { .. }))
    };
    anju.settles().await;
    assert!(!said(&anju));
    for _ in 0..100 {
        astral::old::say(&data, &came).await.unwrap();
        anju.settles().await;
        if said(&anju) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(said(&anju) && !hears.is_finished());
}
