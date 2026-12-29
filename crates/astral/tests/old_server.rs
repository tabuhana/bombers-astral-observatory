//! The words the copy asks today's server's database in, against a real one. Only where
//! `OLD_SERVER` says so, as it needs a PostgreSQL that nothing else uses.

use std::io::Write;
use std::process::{Command, Stdio};

use astral::old::{Old, State};

fn does(sql: &str) {
    let mut psql = Command::new("psql")
        .args(["-X", "-q", "-v", "ON_ERROR_STOP=1", "-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    psql.stdin
        .take()
        .unwrap()
        .write_all(sql.as_bytes())
        .unwrap();
    assert!(psql.wait().unwrap().success());
}

#[test]
fn everything_is_read_and_nothing_else() {
    if std::env::var_os("OLD_SERVER").is_none() {
        return;
    }
    does(include_str!("old_server.sql"));
    let old = Old::read(0).unwrap();

    let names: Vec<_> = old.people.iter().map(|one| &*one.name).collect();
    assert_eq!(names, ["Anju", "Kafei", "Cremia"]);
    let anju = &old.people[0];
    assert_eq!(
        (anju.discord.as_deref(), anju.joined),
        (Some("7"), 1_790_000_000)
    );
    assert_eq!(anju.birthday.as_deref(), Some("03-14"));
    assert_eq!(anju.timezone.as_deref(), Some("Asia/Tokyo"));
    assert!(anju.hidden && !anju.banned && anju.banner.is_none());
    let picture = anju.picture.as_ref().unwrap();
    assert_eq!((picture.x, picture.y, picture.scale), (20.0, 50.0, 1.5));
    assert_eq!(picture.changed, 1_790_000_000_500);
    // Without a profile.
    let cremia = &old.people[2];
    assert!(cremia.banned && cremia.discord.is_none() && !cremia.hidden);
    assert_eq!(cremia.picture.as_ref().unwrap().scale, 1.0);

    let pairs: Vec<_> = old.pairs.iter().map(|one| (one.state, &*one.by)).collect();
    let wanted = [(State::Accepted, "1A"), (State::Blocked, "3C")];
    assert_eq!(pairs, wanted);
    assert_eq!(old.reads[0].id.as_deref(), Some("m2"));
    assert_eq!(
        (old.reads[1].id.as_deref(), old.reads[1].at),
        (None, 1_790_000_001_000)
    );

    // In the order they were changed, without the invite.
    let ids: Vec<_> = old.messages.iter().map(|one| &*one.id).collect();
    assert_eq!(ids, ["m2", "m4", "m1"]);
    let answer = &old.messages[0];
    assert_eq!(answer.words, "two\nlines \"and\" a \\ 🎂");
    assert_eq!(answer.answers.as_deref(), Some("m1"));
    assert!(answer.pinned && !answer.picture && answer.edited.is_none());
    let who = |by: &str| ("👍".to_string(), by.to_string());
    assert_eq!(answer.reactions, [who("2B"), who("1A")]);
    assert!(old.messages[1].picture && old.messages[1].deleted);
    assert_eq!(old.messages[2].edited, Some(1_790_000_003_000));
    assert_eq!((old.invites, old.upto, old.counter), (1, 5, 5));

    let later = Old::read(4).unwrap();
    assert_eq!(later.messages.len(), 1);
    assert_eq!((later.people.len(), later.upto), (3, 5));
}
