//! The real `cup`, with a real Astral and a pretend Discord.

#[path = "../../astral/tests/fake/mod.rs"]
mod fake;

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use cup::{Answer, Ask, Cup, Home, Keys, ask};
use fake::Fake;
use tempfile::TempDir;
use tokio::runtime::Runtime;
use tokio::time::{sleep, timeout};

const ON: &str = "You're on, Anju.";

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
    assert_eq!(computer.off().await, "You're already off.");

    assert_eq!(computer.on().await, ON);
    assert_eq!(computer.on().await, "You're already on, Anju.");
    assert_eq!(computer.off().await, "You're off.");
    assert_eq!(computer.is().await, None);

    assert_eq!(computer.on().await, ON);
    assert_eq!(computer.shown.load(Ordering::SeqCst), 1, "signed in twice");
}

#[tokio::test]
async fn someone_new_is_asked_their_name_until_it_is_one() {
    let fake = Fake::start().await;
    let computer = Computer::typing(&fake.url(""), &["A", "Innkeeper"]);

    assert_eq!(computer.on().await, "You're on, Innkeeper.");
    computer.off().await;
    computer.keys.save("old").unwrap();
    assert_eq!(computer.on().await, "You're on, Innkeeper.", "asked again");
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

    assert_eq!(computer.on().await, ON);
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
    };
    assert_eq!(cup.on().await.unwrap(), ON);
}
