//! From a folder on the user's PC to a folder on somebody else's.

#[path = "../../astral/tests/fake/mod.rs"]
mod fake;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use astral::Pace;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cup::{Get, Home, Not, Reason, Told, get, still_good};
use fake::{Fake, reach};
use library::{Did, Library, New, Seal, Signed, go_over};
use minisign::KeyPair;
use shared::{FILES, LIST, LibraryKeys, List, Need, Offered, Sealed, new_secret};
use tempfile::TempDir;

const LEAD: &str = "Games Lead";

async fn start() -> (Fake, Library) {
    let fake = Fake::start_with(|astral| {
        astral.with_pace(Pace {
            list: Duration::ZERO,
            ..Pace::default()
        })
    })
    .await;
    let library = Library {
        bucket: reach(&fake.shelf),
        seal: Seal::new(&new_secret().unwrap()).unwrap(),
    };
    (fake, library)
}

/// A folder with one file in it.
fn folder(what: &str) -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("art")).unwrap();
    fs::write(folder.path().join("art/what.txt"), what).unwrap();
    folder
}

async fn put(
    library: &Library,
    (thing, version): (&str, &str),
    what: &str,
    bombers: u32,
    needs: &[(&str, &str)],
) -> anyhow::Result<String> {
    let folder = folder(what);
    let need = |(thing, version): &(&str, &str)| Need {
        thing: thing.to_string(),
        version: version.to_string(),
    };
    let new = New {
        thing: thing.to_string(),
        version: version.to_string(),
        folder: folder.path().to_path_buf(),
        bombers,
        needs: needs.iter().map(need).collect(),
        source: None,
        ships: None,
    };
    library.add(new, LEAD, |_| {}).await
}

/// Someone's PC, which knows only the halves of the keys that are in `cup`.
struct Computer {
    folder: TempDir,
    home: Home,
    keys: LibraryKeys,
}

impl Computer {
    fn new(fake: &Fake, library: &Library) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path().join("cup"), &fake.url("")).unwrap();
        let keys = LibraryKeys {
            key: library.seal.public(),
            spare: None,
        };
        Self { folder, home, keys }
    }

    fn shelf(&self) -> PathBuf {
        self.folder.path().join("library")
    }

    fn coming(&self) -> Vec<PathBuf> {
        let coming = fs::read_dir(self.shelf().join(".coming"));
        coming.map_or(Vec::new(), |all| {
            all.map(|one| one.unwrap().path()).collect()
        })
    }

    async fn asks(&self, thing: &str, bombers: u32, check: bool) -> Vec<Told> {
        let told = Mutex::new(Vec::new());
        let asked = Get {
            thing: thing.to_string(),
            into: self.shelf(),
            bombers,
            check,
        };
        let tell = |line| told.lock().unwrap().push(line);
        let worked = get(&self.home, &self.keys, &asked, &tell).await;
        let told = told.into_inner().unwrap();
        assert_eq!(worked, !matches!(told.last(), Some(Told::Not(_))));
        told
    }

    async fn gets(&self, thing: &str) -> Vec<Told> {
        self.asks(thing, 21, false).await
    }

    async fn is_told(&self, thing: &str) -> Reason {
        match self.gets(thing).await.pop() {
            Some(Told::Not(Not { why, .. })) => why,
            other => panic!("{other:?}"),
        }
    }
}

/// The thing, its version, what's in it, and whether it was checked.
fn here(told: &[Told]) -> Vec<(String, String, String, bool)> {
    let here = told.iter().filter_map(|line| match line {
        Told::Here {
            thing,
            version,
            folder,
            checked,
            ..
        } => {
            assert!(folder.is_absolute());
            let what = fs::read_to_string(folder.join("art/what.txt")).unwrap();
            Some((thing.clone(), version.clone(), what, *checked))
        }
        _ => None,
    });
    here.collect()
}

fn is(thing: &str, version: &str, what: &str, checked: bool) -> (String, String, String, bool) {
    let [thing, version, what] = [thing, version, what].map(String::from);
    (thing, version, what, checked)
}

fn file_of(fake: &Fake, number: usize) -> String {
    let files = fake.library.names();
    let mut files = files.into_iter().filter(|name| name.starts_with(FILES));
    files.nth(number).unwrap()
}

fn spoil(fake: &Fake, name: &str, change: impl FnOnce(&mut Vec<u8>)) {
    change(fake.library.files.lock().unwrap().get_mut(name).unwrap());
}

#[tokio::test]
async fn a_game_comes_with_what_it_needs_and_only_once() {
    let (fake, library) = start().await;
    put(&library, ("fuse", "6.0.0"), "fuse", 20, &[])
        .await
        .unwrap();
    let needs = [("fuse", "6.0.0")];
    put(&library, ("game/chess", "2.0.0"), "chess", 20, &needs)
        .await
        .unwrap();
    let computer = Computer::new(&fake, &library);

    let told = computer.asks("game/chess", 21, true).await;
    let [Told::Newest { size, version, .. }] = &told[..] else {
        panic!("{told:?}");
    };
    assert_eq!(version, "2.0.0");
    let all = *size;

    let told = computer.gets("game/chess").await;
    let both = [
        is("fuse", "6.0.0", "fuse", true),
        is("game/chess", "2.0.0", "chess", true),
    ];
    assert_eq!(here(&told), both);
    let getting = told.iter().filter_map(|line| match line {
        Told::Getting {
            done, size, room, ..
        } => Some((*done, *size, *room > *size)),
        _ => None,
    });
    let getting: Vec<_> = getting.collect();
    assert_eq!(getting[0], (0, all, true));
    assert_eq!(getting[getting.len() - 1], (all, all, true));
    assert!(getting.is_sorted());
    assert!(computer.coming().is_empty(), "something was left behind");
    assert!(
        computer
            .shelf()
            .join("game/chess/2.0.0/art/what.txt")
            .is_file()
    );

    let told = computer.gets("game/chess").await;
    assert_eq!((told.len(), here(&told)), (2, both.to_vec()));
    assert_eq!(fake.library.linked.lock().unwrap().len(), 2);
    let told = computer.asks("game/chess", 21, true).await;
    assert!(matches!(told[..], [Told::Newest { size: 0, .. }]));

    // A newer Fuse comes beside it, and the game gets that one from now on.
    put(&library, ("fuse", "6.1.0"), "newer fuse", 20, &[])
        .await
        .unwrap();
    let told = computer.gets("game/chess").await;
    assert_eq!(here(&told)[0], is("fuse", "6.1.0", "newer fuse", true));
    let Some(Told::Here { needs, .. }) = told.last() else {
        panic!("{told:?}");
    };
    assert_eq!(needs[0].version, "6.1.0");
    assert!(computer.shelf().join("fuse/6.0.0").is_dir());
    assert_eq!(fake.library.linked.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn each_bombers_gets_the_newest_it_can_use() {
    let (fake, library) = start().await;
    let computer = Computer::new(&fake, &library);
    assert_eq!(computer.is_told("fuse").await, Reason::NotThere);
    put(&library, ("fuse", "6.0.0"), "old", 21, &[])
        .await
        .unwrap();
    put(&library, ("fuse", "7.0.0"), "new", 22, &[])
        .await
        .unwrap();

    let old = here(&computer.asks("fuse", 21, false).await);
    let new = here(&computer.asks("fuse", 22, false).await);
    assert_eq!(old, [is("fuse", "6.0.0", "old", true)]);
    assert_eq!(new, [is("fuse", "7.0.0", "new", true)]);
    let told = computer.asks("fuse", 20, false).await;
    assert!(matches!(&told[..], [Told::Not(not)] if not.why == Reason::NewerBombers));
    for nothing in ["game/go", "../fuse", "Fuse", ""] {
        assert_eq!(computer.is_told(nothing).await, Reason::NotThere);
    }

    library.back("fuse", LEAD).await.unwrap();
    let back = here(&computer.asks("fuse", 22, false).await);
    assert_eq!(back, [is("fuse", "6.0.0", "old", true)]);
    library.back("fuse", LEAD).await.unwrap();
    assert_eq!(computer.is_told("fuse").await, Reason::NotThere);
    assert!(library.back("fuse", LEAD).await.is_err());
}

#[tokio::test]
async fn a_fetch_goes_on_from_where_it_was() {
    let (fake, library) = start().await;
    // What packs badly, so that there's something to break off in.
    let noise: String = (0..2000).map(|_| new_secret().unwrap()).collect();
    put(&library, ("fuse", "6.0.0"), &noise, 1, &[])
        .await
        .unwrap();
    let computer = Computer::new(&fake, &library);
    let name = file_of(&fake, 0);
    let zip = fake.library.files.lock().unwrap()[&name].clone();

    // `cup` was ended.
    let coming = computer.shelf().join(".coming");
    fs::create_dir_all(&coming).unwrap();
    let hash = Path::new(&name).file_name().unwrap().to_str().unwrap();
    fs::write(coming.join(format!("{hash}.part")), &zip[..10_000]).unwrap();
    // And then the line breaks.
    fake.library.breaks_after.store(20_000, Ordering::SeqCst);

    let told = computer.gets("fuse").await;
    assert_eq!(here(&told), [is("fuse", "6.0.0", &noise, true)]);
    let first =
        matches!(told[0], Told::Getting { done: 10_000, size, .. } if size == zip.len() as u64);
    assert!(first, "{:?}", told[0]);
    let linked = fake.library.linked.lock().unwrap().clone();
    assert_eq!(linked[0], 10_000);
    assert_eq!(linked[1], 30_000, "{linked:?}");
    assert!(computer.coming().is_empty());
}

#[tokio::test]
async fn two_at_once_fetch_it_once() {
    let (fake, library) = start().await;
    put(&library, ("fuse", "6.0.0"), "fuse", 1, &[])
        .await
        .unwrap();
    for game in ["game/chess", "game/go"] {
        let needs = [("fuse", "6.0.0")];
        put(&library, (game, "1.0.0"), game, 1, &needs)
            .await
            .unwrap();
    }
    let computer = Computer::new(&fake, &library);
    let (chess, go) = tokio::join!(computer.gets("game/chess"), computer.gets("game/go"));
    assert_eq!(here(&chess).len(), 2);
    assert_eq!(here(&go).len(), 2);
    assert_eq!(fake.library.linked.lock().unwrap().len(), 3);
    assert!(computer.coming().is_empty());
}

#[tokio::test]
async fn nothing_that_was_changed_on_the_way_gets_in() {
    let (fake, library) = start().await;
    put(&library, ("fuse", "6.0.0"), "fuse", 1, &[])
        .await
        .unwrap();
    let computer = Computer::new(&fake, &library);

    let file = file_of(&fake, 0);
    let good = fake.library.files.lock().unwrap()[&file].clone();
    spoil(&fake, &file, |bytes| bytes[40] ^= 1);
    assert_eq!(computer.is_told("fuse").await, Reason::Broken);
    assert!(!computer.shelf().join("fuse").exists());
    spoil(&fake, &file, |bytes| *bytes = good);

    // A list someone else sealed, on a PC that never saw a good one.
    let stranger = Seal::new(&new_secret().unwrap()).unwrap();
    let list = fake.library.files.lock().unwrap()[LIST].clone();
    let sealed: Sealed = serde_json::from_slice(&list).unwrap();
    let forged = serde_json::to_vec(&stranger.seal(sealed.list)).unwrap();
    spoil(&fake, LIST, |bytes| *bytes = forged);
    let fresh = Computer::new(&fake, &library);
    assert_eq!(fresh.is_told("fuse").await, Reason::Broken);
    // Nor can anything be put up on top of it.
    let up = put(&library, ("fuse", "7.0.0"), "new", 1, &[]).await;
    assert!(up.unwrap_err().to_string().contains("this PC's key"));

    spoil(&fake, LIST, |bytes| *bytes = list.clone());
    assert_eq!(here(&computer.gets("fuse").await).len(), 1);

    // An older list, well sealed, that hides what's newer.
    put(&library, ("fuse", "7.0.0"), "new", 1, &[])
        .await
        .unwrap();
    computer.gets("fuse").await;
    spoil(&fake, LIST, |bytes| *bytes = list);
    let still = here(&computer.gets("fuse").await);
    assert_eq!(still, [is("fuse", "7.0.0", "new", false)]);
}

#[tokio::test]
async fn once_the_spare_was_used_the_other_key_is_worth_nothing() {
    let (fake, mut library) = start().await;
    put(&library, ("fuse", "6.0.0"), "fuse", 1, &[])
        .await
        .unwrap();
    let list = || fake.library.files.lock().unwrap()[LIST].clone();
    let secret = new_secret().unwrap();
    let spare = || Seal::new(&secret).unwrap();
    let computer = || {
        let mut computer = Computer::new(&fake, &library);
        computer.keys.spare = Some(spare().public());
        computer
    };
    let (here_before, new, later) = (computer(), computer(), computer());
    here_before.gets("fuse").await;

    let use_it = |seal: Seal, for_good| {
        let bucket = reach(&fake.shelf);
        let keys = here_before.keys.clone();
        async move { go_over(bucket, &keys, seal, for_good, |_| {}).await }
    };
    let before = list();
    let stranger = Seal::new(&new_secret().unwrap()).unwrap();
    assert!(use_it(stranger, true).await.is_err());
    assert!(!use_it(spare(), false).await.unwrap());
    assert_eq!(list(), before);

    // Whoever has the first key sealed something of their own, with the highest number.
    let sealed: Sealed = serde_json::from_slice(&before).unwrap();
    let theirs = List {
        number: u64::MAX,
        ..sealed.open(&here_before.keys.key).unwrap()
    };
    let theirs = library.seal.seal(serde_json::to_string(&theirs).unwrap());
    let theirs = serde_json::to_vec(&theirs).unwrap();
    spoil(&fake, LIST, |bytes| *bytes = theirs.clone());
    new.gets("fuse").await;

    assert!(use_it(spare(), true).await.unwrap());
    let sealed = list();
    assert!(use_it(spare(), true).await.unwrap(), "not twice");
    assert_eq!(list(), sealed);
    let old = put(&library, ("fuse", "7.0.0"), "old key", 1, &[]).await;
    assert!(old.is_err());
    library.seal = spare();
    put(&library, ("fuse", "7.0.0"), "new", 1, &[])
        .await
        .unwrap();
    for one in [&here_before, &new, &later] {
        let told = here(&one.gets("fuse").await);
        assert_eq!(told, [is("fuse", "7.0.0", "new", true)]);
    }

    spoil(&fake, LIST, |bytes| *bytes = theirs);
    for one in [&here_before, &new, &later] {
        let told = here(&one.gets("fuse").await);
        assert_eq!(told, [is("fuse", "7.0.0", "new", false)]);
    }
}

#[tokio::test]
async fn without_astral_what_is_here_goes_on_working() {
    let (fake, library) = start().await;
    put(&library, ("fuse", "6.0.0"), "fuse", 1, &[])
        .await
        .unwrap();
    put(&library, ("desk", "1.0.0"), "desk", 1, &[])
        .await
        .unwrap();
    let computer = Computer::new(&fake, &library);
    computer.gets("fuse").await;
    put(&library, ("fuse", "6.1.0"), "newer", 1, &[])
        .await
        .unwrap();
    computer.asks("fuse", 1, true).await;

    let never = Computer::new(&fake, &library);
    let _stopped = fake.stop();
    let old = here(&computer.gets("fuse").await);
    assert_eq!(old, [is("fuse", "6.0.0", "fuse", false)]);
    assert_eq!(computer.is_told("desk").await, Reason::NoInternet);
    assert_eq!(never.is_told("fuse").await, Reason::NoInternet);
}

/// Astral behind a line that breaks as often as it's told to.
async fn breaking(fake: &Fake, breaks: Arc<AtomicUsize>) -> String {
    let line = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", line.local_addr().unwrap());
    let astral = fake
        .url("")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    tokio::spawn(async move {
        while let Ok((mut from, _)) = line.accept().await {
            if breaks
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok()
            {
                continue;
            }
            let mut to = tokio::net::TcpStream::connect(&astral).await.unwrap();
            tokio::spawn(async move { tokio::io::copy_bidirectional(&mut from, &mut to).await });
        }
    });
    address
}

#[tokio::test]
async fn a_line_that_breaks_once_is_not_the_end_of_it() {
    let (fake, library) = start().await;
    for thing in ["desk", "fuse"] {
        put(&library, (thing, "1.0.0"), thing, 1, &[])
            .await
            .unwrap();
    }
    let breaks = Arc::new(AtomicUsize::new(1));
    let mut computer = Computer::new(&fake, &library);
    let address = breaking(&fake, breaks.clone()).await;
    computer.home = Home::new(computer.home.folder.clone(), &address).unwrap();
    let desk = here(&computer.gets("desk").await);
    assert_eq!(desk, [is("desk", "1.0.0", "desk", true)]);

    // Now with a list from before, and something that isn't here yet.
    breaks.store(1, Ordering::SeqCst);
    let fuse = here(&computer.gets("fuse").await);
    assert_eq!(fuse, [is("fuse", "1.0.0", "fuse", true)]);

    // What is here isn't kept waiting.
    breaks.store(1, Ordering::SeqCst);
    let desk = here(&computer.gets("desk").await);
    assert_eq!(desk, [is("desk", "1.0.0", "desk", false)]);
}

#[tokio::test]
async fn an_astral_that_never_answers_is_not_waited_for() {
    let (fake, library) = start().await;
    put(&library, ("fuse", "6.0.0"), "fuse", 1, &[])
        .await
        .unwrap();
    let mut computer = Computer::new(&fake, &library);
    computer.gets("fuse").await;

    // It takes the call, and that's all.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", silent.local_addr().unwrap());
    computer.home = Home::new(computer.home.folder.clone(), &address).unwrap();
    let start = std::time::Instant::now();
    let told = here(&computer.gets("fuse").await);
    assert_eq!(told, [is("fuse", "6.0.0", "fuse", false)]);
    assert!(start.elapsed() < Duration::from_secs(8));
}

#[tokio::test]
async fn a_version_never_changes_once_its_up() {
    let (fake, library) = start().await;
    let up = put(&library, ("fuse", "6.0.0"), "fuse", 2, &[]).await;
    assert_eq!(up.unwrap(), "fuse 6.0.0 is up.");
    let again = put(&library, ("fuse", "6.0.0"), "fuse", 2, &[]).await;
    assert_eq!(again.unwrap(), "fuse 6.0.0 is up already.");
    for (thing, what, bombers, needs) in [
        (("fuse", "6.0.0"), "other", 2, &[][..]),
        (("Fuse", "6.0.0"), "fuse", 2, &[]),
        (("fuse", "six"), "fuse", 2, &[]),
        (("game/chess", "1.0.0"), "chess", 2, &[("fuse", "9.0.0")]),
        (("game/chess", "1.0.0"), "chess", 1, &[("fuse", "6.0.0")]),
        (("fuse", "5.0.0"), "older", 2, &[]),
    ] {
        let up = put(&library, thing, what, bombers, needs).await;
        assert!(up.is_err(), "{thing:?}");
    }
    assert_eq!(fake.library.names().len(), 3, "something else went up");

    put(&library, ("fuse", "6.0.1"), "fixed", 2, &[])
        .await
        .unwrap();
    library.back("fuse", "Conductor").await.unwrap();
    let list = library.list().await.unwrap();
    assert_eq!((list.number, list.things["fuse"].len()), (3, 2));
    let log = library.log().await.unwrap();
    let log: Vec<_> = log
        .iter()
        .map(|entry| (entry.by.as_str(), entry.did, entry.version.as_str()))
        .collect();
    let expected = [
        (LEAD, Did::PutUp, "6.0.0"),
        (LEAD, Did::PutUp, "6.0.1"),
        ("Conductor", Did::TookBack, "6.0.1"),
    ];
    assert_eq!(log, expected);
}

#[tokio::test]
async fn nothing_is_taken_back_that_something_needs() {
    let (_fake, library) = start().await;
    for version in ["6.0.0", "6.1.0"] {
        put(&library, ("fuse", version), version, 1, &[])
            .await
            .unwrap();
    }
    for (version, fuse) in [("1.0.0", "6.0.0"), ("2.0.0", "6.1.0")] {
        put(
            &library,
            ("game/chess", version),
            version,
            1,
            &[("fuse", fuse)],
        )
        .await
        .unwrap();
    }
    let why = library.back("fuse", LEAD).await.unwrap_err().to_string();
    assert!(why.starts_with("game/chess 2.0.0 can't"), "{why}");

    library.back("game/chess", LEAD).await.unwrap();
    library.back("fuse", LEAD).await.unwrap();
}

#[tokio::test]
async fn what_is_deleted_is_gone_for_good() {
    let (fake, library) = start().await;
    for (version, what) in [("6.0.0", "old"), ("6.1.0", "oops")] {
        put(&library, ("fuse", version), what, 1, &[])
            .await
            .unwrap();
    }
    let needs = [("fuse", "6.1.0")];
    put(&library, ("game/chess", "1.0.0"), "chess", 1, &needs)
        .await
        .unwrap();
    // The same file under another name goes with it.
    put(&library, ("engine/fuse", "1.0.0"), "oops", 1, &[])
        .await
        .unwrap();
    let oops = library.list().await.unwrap();
    let oops = format!("{FILES}/{}", oops.find("fuse", "6.1.0").unwrap().file);
    let there = || fake.library.names().contains(&oops);
    let fuse = ("fuse", "6.1.0");

    let needed = library.delete(fuse, Some(LEAD), |_| {}).await;
    let why = needed.unwrap_err().to_string();
    assert!(why.starts_with("game/chess 1.0.0 can't"), "{why}");
    library.back("game/chess", LEAD).await.unwrap();

    let said = Mutex::new(Vec::new());
    let say = |line: &str| said.lock().unwrap().push(line.to_string());
    let looked = library.delete(fuse, None, say).await.unwrap();
    assert_eq!(looked, "Nothing was deleted.");
    let said = said.into_inner().unwrap();
    let expected = [
        "  engine/fuse 1.0.0",
        "  fuse 6.1.0",
        "After that, nobody gets engine/fuse any more.",
        "After that, fuse is 6.0.0 again.",
        "Whoever has it on their PC already keeps it.",
    ];
    assert_eq!(said[1..], expected);
    assert!(there());

    let computer = Computer::new(&fake, &library);
    let up = here(&computer.gets("fuse").await);
    assert_eq!(up, [is("fuse", "6.1.0", "oops", true)]);

    library.delete(fuse, Some(LEAD), |_| {}).await.unwrap();
    assert!(!there());
    let now = here(&computer.gets("fuse").await);
    assert_eq!(now, [is("fuse", "6.0.0", "old", true)]);
    assert_eq!(computer.is_told("engine/fuse").await, Reason::NotThere);
    let log = library.log().await.unwrap();
    assert!(
        log[log.len() - 2..]
            .iter()
            .all(|one| one.did == Did::Deleted)
    );

    // Its number is never used again, and doing it twice is no harm.
    assert!(put(&library, fuse, "oops", 1, &[]).await.is_err());
    library.delete(fuse, Some(LEAD), |_| {}).await.unwrap();
    assert_eq!(library.log().await.unwrap().len(), log.len());
    assert!(
        library
            .delete(("fuse", "9.0.0"), None, |_| {})
            .await
            .is_err()
    );
}

#[test]
fn a_look_shows_all_and_sends_nothing() {
    let folder = folder("lines");
    let looks = |more: &[&str]| {
        let library = std::process::Command::new(env!("CARGO_BIN_EXE_library"))
            .arg("add")
            .arg(folder.path())
            .args(more)
            .output()
            .unwrap();
        (
            library.status.success(),
            String::from_utf8(library.stdout).unwrap(),
        )
    };
    let outlines = [
        "--look",
        "--thing",
        "weather/outlines",
        "--version",
        "1.0.0",
    ];
    let (went, said) = looks(&outlines);
    assert!(went);
    let said: Vec<_> = said.lines().collect();
    assert_eq!(said[0], "weather/outlines 1.0.0, for everybody:");
    assert_eq!(said[1], "  art/what.txt  5 bytes");
    assert_eq!(said[3], "Nothing was sent.");
    assert!(!looks(&["--look"]).0);
    // Without a look it has to say who.
    assert!(!looks(&outlines[1..]).0);
}

#[tokio::test]
async fn astral_hands_out_only_the_library() {
    let (fake, library) = start().await;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let asks = async |path: &str| http.get(fake.url(path)).send().await.unwrap();
    assert_eq!(asks("/library").await.status(), 404);
    put(&library, ("fuse", "6.0.0"), "fuse", 1, &[])
        .await
        .unwrap();
    assert_eq!(asks("/library").await.status(), 200);

    let sent = asks(&format!("/library/{}", "0f".repeat(32))).await;
    assert_eq!(sent.status(), 307);
    let link = sent.headers()["location"].to_str().unwrap();
    assert!(link.starts_with(&fake.shelf) && !link.contains("bucket-secret"));
    for odd in ["list.json", "log.json", "..%2Flog.json", "0F"] {
        let sent = asks(&format!("/library/{odd}")).await;
        assert_eq!(sent.status(), 404, "{odd}");
    }
    let without = Fake::start_with(|astral| astral.with_library(None)).await;
    let none = http.get(without.url("/library")).send().await.unwrap();
    assert_eq!(none.status(), 503);
}

#[tokio::test]
async fn what_came_can_be_checked_again_later() {
    let (fake, library) = start().await;
    let pc = Computer::new(&fake, &library);
    let bombers = ("bombers", "27.0.0");
    put(&library, bombers, "all of it", 0, &[]).await.unwrap();
    pc.gets("bombers").await;
    let folder = pc.shelf().join("bombers/27.0.0");
    let one = Need {
        thing: "bombers".to_string(),
        version: "27.0.0".to_string(),
    };
    let good = || still_good(&pc.home, &pc.keys, &one, &folder).unwrap();
    assert!(good());

    let file = folder.join("art/what.txt");
    fs::write(&file, "something else").unwrap();
    assert!(!good(), "changed");
    fs::write(&file, "all of it").unwrap();
    let beside = folder.join("version.dll");
    fs::write(&beside, "").unwrap();
    assert!(!good(), "something beside it");
    fs::remove_file(beside).unwrap();
    assert!(good());

    let other = Need {
        version: "28.0.0".to_string(),
        ..one.clone()
    };
    assert!(!still_good(&pc.home, &pc.keys, &other, &folder).unwrap());
    let keys = LibraryKeys {
        key: Seal::new(&new_secret().unwrap()).unwrap().public(),
        spare: None,
    };
    assert!(still_good(&pc.home, &keys, &one, &folder).is_err());
}

/// The user, with an update key that was made up for this.
struct Signer {
    folder: TempDir,
    keys: KeyPair,
}

impl Signer {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let keys = KeyPair::generate_unencrypted_keypair().unwrap();
        Self { folder, keys }
    }

    fn public(&self) -> String {
        BASE64_STANDARD.encode(self.keys.pk.to_box().unwrap().to_string())
    }

    /// Signs the way the old one's tools do, and puts the program there under `name`.
    fn signs(&self, name: &str, signed_as: &str, program: &[u8]) -> PathBuf {
        let comment = format!("timestamp:1798522159\tfile:{signed_as}");
        let keys = &self.keys;
        let signature =
            minisign::sign(Some(&keys.pk), &keys.sk, program, Some(&comment), None).unwrap();
        let path = self.folder.path().join(name);
        fs::write(&path, program).unwrap();
        let signature = BASE64_STANDARD.encode(signature.to_string());
        fs::write(self.folder.path().join(format!("{name}.sig")), signature).unwrap();
        path
    }

    fn reads(&self, path: &Path) -> anyhow::Result<Signed> {
        Signed::read(path, &self.public())
    }

    /// Does what the old one's updater does with the answer.
    async fn takes(&self, offered: &Offered) -> Vec<u8> {
        let got = reqwest::get(&offered.url).await.unwrap();
        assert_eq!(got.status(), 200);
        assert_eq!(got.content_length(), Some(offered.size));
        let program = got.bytes().await.unwrap().to_vec();
        let text = |text: &str| String::from_utf8(BASE64_STANDARD.decode(text).unwrap()).unwrap();
        let key = minisign_verify::PublicKey::decode(&text(&self.public())).unwrap();
        let signature = minisign_verify::Signature::decode(&text(&offered.signature)).unwrap();
        key.verify(&program, &signature, true).unwrap();
        program
    }
}

#[tokio::test]
async fn whoever_has_the_old_bombers_gets_the_one_that_was_signed() {
    let (fake, library) = start().await;
    let user = Signer::new();
    let asks = async |path: &str| reqwest::get(fake.url(path)).await.unwrap();
    let offered = async || -> Offered {
        let answer = asks("/get/bombers.json").await;
        assert_eq!(answer.status(), 200);
        answer.json().await.unwrap()
    };
    assert_eq!(asks("/get/bombers.json").await.status(), 404);
    assert_eq!(asks("/get/Bombers-27.exe").await.status(), 404);

    let first = user.signs("Bombers-27.exe", "Bombers-27.exe", b"twenty-seven");
    library
        .offer(user.reads(&first).unwrap(), LEAD)
        .await
        .unwrap();
    let up = offered().await;
    assert_eq!((up.version.as_str(), up.size), ("27.0.0", 12));
    assert_eq!(up.url, fake.url("/get/Bombers-27.exe"));
    assert_eq!(user.takes(&up).await, b"twenty-seven");
    // It isn't a thing of the library, and nothing else can be had there.
    assert!(library.list().await.unwrap().things.is_empty());
    for other in ["Bombers-28.exe", "list.json", "log.json", "..%2Flog.json"] {
        assert_eq!(
            asks(&format!("/get/{other}")).await.status(),
            404,
            "{other}"
        );
    }

    // The same again is no harm, and another one under its number isn't taken.
    library
        .offer(user.reads(&first).unwrap(), LEAD)
        .await
        .unwrap();
    let other = user.signs("Bombers-27.exe", "Bombers-27.exe", b"something else");
    assert!(
        library
            .offer(user.reads(&other).unwrap(), LEAD)
            .await
            .is_err()
    );
    assert_eq!(offered().await, up);

    let next = user.signs("Bombers-28.exe", "Bombers-28.exe", b"twenty-eight");
    library
        .offer(user.reads(&next).unwrap(), LEAD)
        .await
        .unwrap();
    assert_eq!(user.takes(&offered().await).await, b"twenty-eight");
    assert_eq!(asks("/get/Bombers-27.exe").await.status(), 404);

    library.no_offer(LEAD).await.unwrap();
    assert_eq!(asks("/get/bombers.json").await.status(), 404);
    assert_eq!(asks("/get/Bombers-28.exe").await.status(), 404);
    library.no_offer(LEAD).await.unwrap();
    // What was taken back doesn't come again when the bucket can't be asked.
    fake.library.down.store(true, Ordering::SeqCst);
    assert_eq!(asks("/get/bombers.json").await.status(), 503);
    fake.library.down.store(false, Ordering::SeqCst);
    let log = library.log().await.unwrap();
    let did: Vec<_> = log.iter().map(|one| (one.did, &*one.version)).collect();
    let expected = [
        (Did::PutUp, "27"),
        (Did::PutUp, "28"),
        (Did::TookBack, "28"),
    ];
    assert_eq!(did, expected);
}

#[test]
fn only_what_the_old_bombers_would_take_goes_up() {
    let user = Signer::new();
    let why = |path: &Path| user.reads(path).err().unwrap().to_string();
    let name = "Bombers-27.exe";

    let wrong = user.signs("Bombers.exe", "Bombers.exe", b"it");
    assert!(why(&wrong).contains("wrong name"));
    let old = user.signs(name, "install-bombers-27.exe", b"it");
    assert!(why(&old).contains("signed as install-bombers-27.exe"));
    let here = user.signs(name, name, b"it, bombers: only for the pc that made it");
    assert!(why(&here).contains("only for trying"));

    let good = user.signs(name, name, b"it");
    assert_eq!(user.reads(&good).unwrap().offer.number, 27);
    assert!(Signed::read(&good, library::UPDATE_KEY).is_err());
    fs::write(&good, "It").unwrap();
    assert!(why(&good).contains("isn't what was signed"));
    let beside = user.folder.path().join("Bombers-27.exe.sig");
    fs::write(&beside, "nonsense").unwrap();
    assert!(why(&good).contains("isn't a signature"));
    fs::remove_file(beside).unwrap();
    assert!(why(&good).contains("sign it first"));
}
