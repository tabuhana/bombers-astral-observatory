//! Two real `cup` that pass files straight, brought together by a real Astral.

mod computer;
#[path = "../../astral/tests/fake/mod.rs"]
mod fake;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use computer::{Cable, Computer, Is};
use cup::{Act, Answer, Ask, Screen, ask};
use fake::Fake;
use shared::{Between, Direct, DirectWith, News, Passes, Passing};
use tempfile::TempDir;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(60);

struct Someone {
    computer: Computer,
    /// How the other one is called here.
    friend: String,
    folder: TempDir,
}

impl Someone {
    async fn does(&self, what: Direct) -> Result<Vec<DirectWith>, String> {
        let answer = ask(&self.computer.cup.home, &Ask::Direct(what)).await;
        match answer.unwrap().unwrap() {
            Answer::Direct(all) => Ok(all),
            Answer::Trouble(why) => Err(why),
            other => panic!("{other:?}"),
        }
    }

    async fn joins(&self) {
        let (friend, folder) = (self.friend.clone(), self.folder.path().to_path_buf());
        self.does(Direct::Join { friend, folder }).await.unwrap();
    }

    async fn sends(&self, mark: &str, file: &Path) -> Result<Vec<DirectWith>, String> {
        let (friend, mark) = (self.friend.clone(), mark.to_string());
        let file = file.to_path_buf();
        self.does(Direct::Send { friend, mark, file }).await
    }

    async fn screen(&self) -> Screen {
        Screen::open(&self.computer.cup.home)
            .await
            .unwrap()
            .unwrap()
    }

    fn files(&self) -> Vec<String> {
        let there = fs::read_dir(self.folder.path()).unwrap();
        let there = there.map(|one| one.unwrap().file_name().into_string().unwrap());
        let mut there: Vec<_> = there.collect();
        there.sort();
        there
    }
}

async fn two(fake: &Fake, his_way: &str) -> (Someone, Someone) {
    let mut both = Vec::new();
    for (id, name, address) in [("7", "Anju", fake.url("")), ("8", "Kafei", his_way.into())] {
        *fake.discord.who.lock().unwrap() = Some((id.to_string(), name.to_string()));
        let computer = Computer::typing(&address, &["", ""]);
        computer.on().await;
        both.push(computer);
    }
    let code = both[0].cup.friends().await.unwrap().code;
    both[1].cup.add(&code).await.unwrap();
    both[0].cup.act(Act::Accept, "Kafei").await.unwrap();
    let mut someone = Vec::new();
    for computer in both {
        let friend = computer.cup.friends().await.unwrap().online[0].id.clone();
        let folder = tempfile::tempdir().unwrap();
        someone.push(Someone {
            computer,
            friend,
            folder,
        });
    }
    let kafei = someone.pop().unwrap();
    (someone.pop().unwrap(), kafei)
}

/// Waits until this screen hears a list like it.
async fn until<T>(screen: &mut Screen, like: impl Fn(&[DirectWith]) -> Option<T>) -> T {
    let hear = async {
        loop {
            if let News::Direct { with } = screen.hear().await.unwrap().expect("cup went off")
                && let Some(found) = like(&with)
            {
                return found;
            }
        }
    };
    timeout(WAIT, hear).await.expect("heard nothing like it")
}

async fn until_is(screen: &mut Screen, wanted: Option<Between>) {
    let is = |all: &[DirectWith]| (all.first().map(|with| with.now) == wanted).then_some(());
    until(screen, is).await;
}

async fn until_over(screen: &mut Screen, mark: &str) -> Passing {
    let over = |all: &[DirectWith]| {
        let mut files = all.iter().flat_map(|with| &with.files);
        let over = files.find(|file| file.mark == mark && file.now.is_over());
        over.cloned()
    };
    until(screen, over).await
}

fn file(folder: &Path, name: &str, size: usize) -> PathBuf {
    let file = folder.join(name);
    let bytes: Vec<u8> = (0..size).map(|at| (at / 7 % 251) as u8).collect();
    fs::write(&file, bytes).unwrap();
    file
}

#[tokio::test]
async fn both_join_and_either_sends_until_one_leaves() {
    let fake = Fake::start().await;
    let (anju, kafei) = two(&fake, &fake.url("")).await;
    let (mut hers, mut his) = (anju.screen().await, kafei.screen().await);
    let from = tempfile::tempdir().unwrap();
    let mask = file(from.path(), "mask.bin", 3_000_001);
    assert!(anju.sends("1", &mask).await.is_err(), "nobody joined");

    anju.joins().await;
    until_is(&mut hers, Some(Between::Waiting)).await;
    until_is(&mut his, Some(Between::There)).await;
    // What is there already goes as soon as he joins.
    let files = anju.sends("1", &mask).await.unwrap();
    assert_eq!(files[0].files[0].now, Passes::Waits);
    kafei.joins().await;
    let came = until_over(&mut his, "1").await;
    let place = kafei.folder.path().join("mask.bin");
    assert_eq!((came.now, came.out), (Passes::Done, false));
    assert_eq!(came.place, Some(place.clone()));
    assert!(fs::read(&mask).unwrap() == fs::read(place).unwrap());
    let went = until_over(&mut hers, "1").await;
    assert_eq!(
        (went.now, went.out, went.here),
        (Passes::Done, true, 3_000_001)
    );

    // As it's typed.
    let said = kafei
        .computer
        .cup
        .send(std::slice::from_ref(&mask), None, &|_| {});
    assert_eq!(said.await.unwrap(), "Anju has it.");
    assert_eq!(anju.files(), ["mask.bin"]);
    let page = kafei.computer.cup.p2p().await.unwrap();
    assert!(
        page.starts_with("Anju: connected\n  mask.bin: saved as"),
        "{page}"
    );

    assert!(anju.sends("2", &from.path().join("gone")).await.is_err());
    let said = kafei.computer.cup.p2p_stop("Anju").await.unwrap();
    assert_eq!(said, "You aren't connected with Anju any more.");
    until_is(&mut hers, None).await;
    assert!(anju.does(Direct::List).await.unwrap().is_empty());
    assert!(anju.sends("3", &mask).await.is_err());
}

#[tokio::test]
async fn it_goes_on_by_itself_after_a_computer_was_off() {
    let fake = Fake::start().await;
    let (anju, kafei) = two(&fake, &fake.url("")).await;
    let (mut hers, mut his) = (anju.screen().await, kafei.screen().await);
    let from = tempfile::tempdir().unwrap();
    let mask = file(from.path(), "mask.bin", 150_000_000);
    anju.joins().await;
    kafei.joins().await;
    until_is(&mut his, Some(Between::Open)).await;
    anju.sends("1", &mask).await.unwrap();
    let halfway = |all: &[DirectWith]| {
        let file = all.first()?.files.first()?;
        (file.here > 40_000_000).then_some(file.now)
    };
    assert_eq!(
        until(&mut his, halfway).await,
        Passes::Goes,
        "too fast to stop"
    );
    kafei.computer.off().await;
    until_is(&mut hers, Some(Between::Waiting)).await;
    assert_eq!(kafei.files(), ["mask.bin.part"]);

    kafei.computer.on().await;
    let mut his = kafei.screen().await;
    kafei.joins().await;
    let came = until_over(&mut his, "1").await;
    assert_eq!(came.now, Passes::Done, "{came:?}");
    assert_eq!(kafei.files(), ["mask.bin"]);
    let place = kafei.folder.path().join("mask.bin");
    assert!(fs::read(&mask).unwrap() == fs::read(place).unwrap());
    assert_eq!(until_over(&mut hers, "1").await.now, Passes::Done);
}

#[tokio::test]
async fn it_needs_astral_only_to_find_each_other() {
    let fake = Fake::start().await;
    let cable = Cable::to(&fake).await;
    let (anju, kafei) = two(&fake, &cable.address).await;
    let (mut hers, mut his) = (anju.screen().await, kafei.screen().await);
    let from = tempfile::tempdir().unwrap();
    let mask = file(from.path(), "mask.bin", 1_000_000);
    anju.joins().await;
    kafei.joins().await;
    until_is(&mut his, Some(Between::Open)).await;
    cable.is(Is::Cut);
    kafei.computer.until_connected(false).await;
    anju.sends("1", &mask).await.unwrap();
    assert_eq!(until_over(&mut his, "1").await.now, Passes::Done);

    // Stopped by whoever takes it, and the next one still goes.
    let large = file(from.path(), "large.bin", 300_000_000);
    anju.sends("2", &large).await.unwrap();
    anju.sends("3", &mask).await.unwrap();
    let goes = |all: &[DirectWith]| {
        let mut files = all.first()?.files.iter();
        files
            .find(|file| file.mark == "2" && file.here > 0)
            .map(drop)
    };
    until(&mut his, goes).await;
    let (friend, mark) = (kafei.friend.clone(), "2".to_string());
    kafei.does(Direct::Stop { friend, mark }).await.unwrap();
    assert_eq!(until_over(&mut his, "3").await.now, Passes::Done);
    let failed = until_over(&mut hers, "2").await;
    assert_eq!(failed.why.as_deref(), Some("Your friend stopped it."));
    assert_eq!(kafei.files(), ["mask (2).bin", "mask.bin"]);

    // He's no friend any more, and so it's over, also without a line of his own.
    anju.computer.cup.act(Act::Remove, "Kafei").await.unwrap();
    until_is(&mut hers, None).await;
    until_is(&mut his, None).await;
    let (friend, folder) = (anju.friend.clone(), anju.folder.path().to_path_buf());
    anju.does(Direct::Join { friend, folder }).await.unwrap();
    until_is(&mut hers, Some(Between::Waiting)).await;
    until_is(&mut hers, None).await;
}
