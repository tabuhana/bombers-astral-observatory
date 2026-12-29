//! The part of `cup` that stays on after the command is done. Only it ever
//! connects, so no other command can turn `cup` on by itself.

use std::future::pending;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{Context, Error, Result};
use interprocess::local_socket::tokio::{Listener, Stream};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::beside::Beside;
use crate::line::Line;
use crate::local::{self, Answer, Ask};
use crate::on::NotOn;
use crate::staying::Staying;
use crate::{Home, home, inherit};

/// What it tells the `cup on` that started it, once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

impl Began {
    pub fn not(error: &Error) -> Self {
        match error.is::<NotOn>() {
            true => Self::Away {
                why: error.root_cause().to_string(),
            },
            false => Self::Failed {
                why: format!("{error:#}"),
            },
        }
    }
}

/// Leaves a `cup` running behind this one, and says how it began.
pub async fn start(program: &Path, home: &Home, key: &str, with: Option<&Beside>) -> Result<Began> {
    inherit::nothing();
    let mut command = Command::new(program);
    command
        .arg("stay")
        .env(home::FOLDER, &home.folder)
        .env(home::ADDRESS, home.astral.as_str())
        .current_dir(&home.folder)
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
    let (door, staying, line) = match begin(home, key, with).await {
        Ok(Some(began)) => began,
        Ok(None) => return report(&Began::Refused),
        Err(error) => return report(&Began::not(&error)),
    };
    let name = staying.name.clone();
    report(&Began::On { name })?;

    let alone = async {
        match beside {
            Some(beside) => beside.ended().await,
            None => pending().await,
        }
        if !staying.goes_with_another() {
            pending().await
        }
    };
    let over = async {
        tokio::select! {
            off = until_off(&door, &staying) => Some(off),
            () = alone => None,
        }
    };
    let ended = staying.run(home, key, line, over).await;
    home.take_sign();
    // Off is only said once `cup on` would work again.
    drop(door);
    drop(lock);
    if let Some(Some(off)) = ended {
        local::say(&off?, &Answer::Off).await?;
    }
    Ok(())
}

async fn begin(
    home: &Home,
    key: &str,
    with: Option<u32>,
) -> Result<Option<(Listener, Arc<Staying>, Line)>> {
    let door = local::open(home)?;
    let Some((staying, line)) = Staying::begin(home, key, with).await? else {
        return Ok(None);
    };
    home.put_sign()?;
    Ok(Some((door, Arc::new(staying), line)))
}

/// Answers until someone asks for off, and returns whoever is waiting to hear it.
async fn until_off(door: &Listener, staying: &Arc<Staying>) -> Result<Stream> {
    loop {
        let caller = local::next(door).await?;
        if matches!(caller.ask, Ask::Off) {
            return Ok(caller.talk);
        }
        let staying = staying.clone();
        tokio::spawn(async move { local::serve(caller, &staying).await });
    }
}

fn report(began: &Began) -> Result<()> {
    let mut out = std::io::stdout();
    writeln!(out, "{}", serde_json::to_string(began)?)?;
    Ok(out.flush()?)
}
