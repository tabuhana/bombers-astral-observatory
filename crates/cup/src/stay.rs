//! The part of `cup` that stays on after the command is done. Only it ever
//! connects, so no other command can turn `cup` on by itself.

use std::future::pending;
use std::io::Write;
use std::pin::pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result};
use interprocess::local_socket::tokio::Listener;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time::{sleep, timeout};

use crate::astral::Astral;
use crate::beside::Beside;
use crate::line::Line;
use crate::local::{self, Answer};
use crate::on::NotOn;
use crate::programs::Programs;
use crate::{Cup, Home, home, inherit};

const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
// Someone else hosts a match 10 seconds after its host is gone, and a call waits 30.
const LONGEST_WAIT_PLAYING: Duration = Duration::from_secs(4);

const GOODBYE: Duration = Duration::from_secs(1);

/// What it tells the `cup on` that started it, once.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Began {
    On {
        name: String,
    },
    Already,
    Refused,
    /// Astral can't be reached.
    Away {
        why: String,
    },
    Failed {
        why: String,
    },
}

/// Leaves a `cup` running behind this one, and says how it began.
pub async fn start(cup: &Cup, key: &str, with: Option<&Beside>) -> Result<Began> {
    inherit::nothing();
    let mut command = Command::new(&cup.program);
    command
        .arg("stay")
        .env(home::FOLDER, &cup.home.folder)
        .env(home::ADDRESS, cup.home.astral.as_str())
        .current_dir(&cup.home.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(with) = with {
        command.arg("--with").arg(with.number.to_string());
    }
    apart(&mut command);
    let mut stay = command.spawn().context("cup couldn't start")?;

    // Not as an argument, which every program on the computer can see.
    let mut tell = stay.stdin.take().context("cup couldn't start")?;
    tell.write_all(format!("{key}\n").as_bytes()).await?;
    drop(tell);
    let mut began = String::new();
    let told = stay.stdout.take().context("cup couldn't start")?;
    BufReader::new(told).read_line(&mut began).await?;
    serde_json::from_str(&began).context("cup stopped before it was on")
}

// So closing the terminal doesn't take it along.
#[cfg(windows)]
fn apart(command: &mut Command) {
    const DETACHED_PROCESS: u32 = 0x8;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(unix)]
fn apart(command: &mut Command) {
    command.process_group(0);
}

/// With a program's number it goes off by itself when that one ends.
pub async fn stay(home: &Home, with: Option<u32>) -> Result<()> {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key)?;
    let key = key.trim();
    let beside = match with.map(Beside::open).transpose() {
        Ok(beside) => beside,
        Err(error) => {
            let why = format!("{error:#}");
            return report(&Began::Failed { why });
        }
    };
    let Some(lock) = home.claim()? else {
        return report(&Began::Already);
    };
    let (door, line) = match begin(home, key).await {
        Ok((door, Some(line))) => (door, line),
        Ok((_, None)) => return report(&Began::Refused),
        Err(error) if error.is::<NotOn>() => {
            let why = error.root_cause().to_string();
            return report(&Began::Away { why });
        }
        Err(error) => {
            let why = format!("{error:#}");
            return report(&Began::Failed { why });
        }
    };
    let astral = Astral::new(&home.astral, key)?;
    let name = line.name.clone();
    report(&Began::On { name: name.clone() })?;

    let now = Mutex::new(Answer::On {
        name,
        connected: true,
        with,
    });
    let programs = Arc::new(Programs::new(&home.folder));
    line.is_there(&programs);
    let mut line = pin!(keep(home, key, line, &now, &programs));
    let alone = async {
        match beside {
            Some(beside) => beside.ended().await,
            None => pending().await,
        }
        if !goes_with_another(&now) {
            pending().await
        }
    };
    let mut is_refused = false;
    let off = tokio::select! {
        off = local::answer(door, &now, &astral, &programs) => Some(off?),
        () = alone => None,
        () = &mut line => {
            is_refused = true;
            None
        }
        () = programs.screens.upload(&astral) => None,
    };
    if !is_refused {
        let goodbye = timeout(GOODBYE, programs.calls.off());
        tokio::select! {
            _ = goodbye => {}
            () = line => {}
        }
    }
    programs.directs.off().await;
    home.take_sign();
    // Off is only said once `cup on` would work again.
    drop(lock);
    if let Some(off) = off {
        local::say(&off, &Answer::Off).await?;
    }
    Ok(())
}

async fn begin(home: &Home, key: &str) -> Result<(Listener, Option<Line>)> {
    let door = local::open(home)?;
    let line = Line::open(&home.astral, key).await?;
    if line.is_some() {
        home.put_sign()?;
    }
    Ok((door, line))
}

fn report(began: &Began) -> Result<()> {
    let mut out = std::io::stdout();
    writeln!(out, "{}", serde_json::to_string(began)?)?;
    Ok(out.flush()?)
}

/// Connects again whenever the line goes, until Astral refuses the key.
async fn keep(home: &Home, key: &str, mut line: Line, now: &Mutex<Answer>, programs: &Programs) {
    loop {
        line.hold(programs).await;
        connected_is(false, now);
        let mut wait = FIRST_WAIT;
        line = loop {
            sleep(wait).await;
            match Line::open(&home.astral, key).await {
                Ok(Some(line)) => break line,
                Ok(None) => return,
                Err(_) => {
                    let longest = match programs.need_the_line() {
                        true => LONGEST_WAIT_PLAYING,
                        false => LONGEST_WAIT,
                    };
                    wait = (wait * 2).min(longest);
                }
            }
        };
        connected_is(true, now);
        line.is_there(programs);
    }
}

fn goes_with_another(now: &Mutex<Answer>) -> bool {
    let now = now.lock().unwrap_or_else(PoisonError::into_inner);
    matches!(*now, Answer::On { with: Some(_), .. })
}

fn connected_is(is: bool, now: &Mutex<Answer>) {
    let mut now = now.lock().unwrap_or_else(PoisonError::into_inner);
    if let Answer::On { connected, .. } = &mut *now {
        *connected = is;
    }
}
