//! Someone's computer, with the real `cup` on it and its own cable to Astral.
#![allow(dead_code, reason = "each program of tests uses its own part")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use cup::{Answer, Ask, Communion, Cup, Home, Keys, Stays, ask};
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::sync::watch;
use tokio::time::{sleep, timeout};

use crate::fake::Fake;

// The computer's own password store is left alone.
#[derive(Default)]
pub struct Memory(pub Mutex<Option<String>>);

impl Keys for Memory {
    fn load(&self) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn save(&self, key: &str) -> Result<()> {
        *self.0.lock().unwrap() = Some(key.to_string());
        Ok(())
    }
}

/// In `within.rs` nothing stays behind `cup`: it is typed next to a program that has
/// Communion in it.
pub const WITHIN: bool = matches!(env!("CARGO_CRATE_NAME").as_bytes(), b"within");

/// Someone's computer. Whatever happens in a test, no `cup` is left on.
pub struct Computer {
    pub cup: Arc<Cup>,
    pub keys: Arc<Memory>,
    pub shown: Arc<AtomicUsize>,
    /// None when `cup` stays on by itself.
    pub communion: Option<Communion>,
    _folder: TempDir,
}

impl Computer {
    /// Whoever is asked something here presses Enter.
    pub fn new(astral: &str) -> Self {
        Self::typing(astral, &[""])
    }

    pub fn typing(astral: &str, typed: &[&str]) -> Self {
        let typed: Vec<_> = typed.iter().rev().map(|line| line.to_string()).collect();
        let typed = Mutex::new(typed);
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().to_path_buf();
        let keys = Arc::new(Memory::default());
        let shown = Arc::new(AtomicUsize::default());
        let count = shown.clone();
        let home = Home::new(home, astral).unwrap();
        let communion = WITHIN.then(|| {
            let show = Box::new(|_: &str| panic!("it signed in by itself"));
            let communion = Communion::with(home.clone(), keys.clone(), show);
            communion.unwrap().expect("another has the folder")
        });
        let cup = Cup {
            home,
            keys: keys.clone(),
            stays: match WITHIN {
                true => Stays::There,
                false => Stays::Behind(env!("CARGO_BIN_EXE_cup").into()),
            },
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
            communion,
            _folder: folder,
        }
    }

    pub async fn on(&self) -> String {
        self.cup.on().await.unwrap()
    }

    pub async fn off(&self) -> String {
        self.cup.off().await.unwrap()
    }

    pub async fn is(&self) -> Option<Answer> {
        ask(&self.cup.home, &Ask::Who).await.unwrap()
    }

    pub async fn until_connected(&self, wanted: bool) {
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
        // It ends with the test, and couldn't answer from here.
        if self.communion.is_some() {
            return;
        }
        let cup = self.cup.clone();
        let off = move || Runtime::new().unwrap().block_on(cup.off());
        let _ = std::thread::spawn(off).join();
    }
}

/// The cable between one computer and Astral.
pub struct Cable {
    pub address: String,
    state: watch::Sender<Is>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Is {
    In,
    /// Nothing passes and nobody is told, like a cable that's pulled or a PC asleep.
    Pulled,
    /// Every line over it breaks at once.
    Cut,
}

impl Cable {
    pub async fn to(fake: &Fake) -> Self {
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

    pub fn is(&self, state: Is) {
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
