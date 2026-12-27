//! A file from one computer to the other. What the other side says is a stranger's word:
//! it can only put a file in the one folder, and only as much as it said.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use quinn::{RecvStream, SendStream, VarInt, WriteError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::save::Part;
use crate::straight::Way;

const LONGEST_WORD: usize = 4 * 1024;
const PIECE: usize = 256 * 1024;
const HASH: usize = 32;

#[derive(Serialize, Deserialize)]
struct Offer {
    name: String,
    size: u64,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Answer {
    Yes,
    /// It can't be saved there: no room, most of the time.
    CantSave,
    /// What came isn't what was sent.
    Broken,
}

impl Answer {
    fn went(self) -> Result<()> {
        match self {
            Self::Yes => Ok(()),
            Self::CantSave => bail!("Your friend's computer can't save it. It may be full."),
            Self::Broken => bail!("It didn't arrive whole."),
        }
    }
}

/// `tell` hears how much has gone out. It goes only as fast as the friend's disk takes it.
pub async fn send(way: &Way, file: &Path, tell: &(dyn Fn(u64) + Sync)) -> Result<()> {
    let name = file.file_name().context("That isn't a file.")?;
    let name = name.to_string_lossy().into_owned();
    let mut from = File::open(file)
        .await
        .with_context(|| format!("{name} can't be read"))?;
    let there = from.metadata().await?;
    if !there.is_file() {
        bail!("{name} isn't a file.");
    }
    let size = there.len();

    let (mut to, mut back) = way.connection.open_bi().await?;
    say(&mut to, &Offer { name, size }).await?;
    hear::<Answer>(&mut back).await?.went()?;
    let sent = pour(&mut from, &mut to, size, tell).await;
    if let Err(error) = &sent
        && !error.is::<WriteError>()
    {
        // Otherwise it would look like the end of it.
        let _ = to.reset(VarInt::from_u32(1));
        return sent;
    }
    // Why they stopped taking it says more than that they did.
    match hear::<Answer>(&mut back).await {
        Ok(answer) => answer.went().and(sent),
        Err(error) => sent.and(Err(error)),
    }
}

async fn pour(
    from: &mut File,
    to: &mut SendStream,
    size: u64,
    tell: &(dyn Fn(u64) + Sync),
) -> Result<()> {
    let mut piece = vec![0; PIECE];
    let mut hash = Sha256::new();
    let mut gone = 0;
    while gone < size {
        let most = (size - gone).min(PIECE as u64) as usize;
        let had = from.read(&mut piece[..most]).await?;
        if had == 0 {
            bail!("The file got shorter while it was sent.");
        }
        hash.update(&piece[..had]);
        to.write_all(&piece[..had]).await?;
        gone += had as u64;
        tell(gone);
    }
    to.write_all(&hash.finalize()).await?;
    Ok(to.finish()?)
}

/// One file they send. `tell` hears its name, how much is here, and how big it is.
pub async fn take(
    way: &Way,
    folder: &Path,
    tell: &(dyn Fn(&str, u64, u64) + Sync),
) -> Result<PathBuf> {
    let (mut back, mut from) = way.connection.accept_bi().await?;
    let offer: Offer = hear(&mut from).await?;
    let opened = Part::begin(folder, &offer.name).and_then(|(part, to)| {
        // Takes the room now, so a full disk says so before anything comes.
        to.set_len(offer.size)?;
        Ok((part, File::from_std(to)))
    });
    let (part, mut to) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            say(&mut back, &Answer::CantSave).await?;
            return Err(error);
        }
    };
    say(&mut back, &Answer::Yes).await?;
    let name = part.name();
    let tell = |here| tell(&name, here, offer.size);
    let filled = fill(&mut from, &mut to, offer.size, &tell).await;
    let (answer, went) = match filled {
        Ok(true) => {
            drop(to.into_std().await);
            match part.whole() {
                Ok(file) => (Answer::Yes, Ok(file)),
                Err(error) => (Answer::CantSave, Err(error)),
            }
        }
        Ok(false) => {
            let broken = anyhow::anyhow!("{name} didn't arrive whole, so it wasn't kept.");
            (Answer::Broken, Err(broken))
        }
        Err(error) => (Answer::CantSave, Err(error)),
    };
    // Whoever leaves right after this mustn't take the answer along.
    if say(&mut back, &answer).await.is_ok() && back.finish().is_ok() {
        let _ = back.stopped().await;
    }
    went
}

/// Whether it's what was sent.
async fn fill(
    from: &mut RecvStream,
    to: &mut File,
    size: u64,
    tell: &(dyn Fn(u64) + Sync),
) -> Result<bool> {
    let mut piece = vec![0; PIECE];
    let mut hash = Sha256::new();
    let mut here = 0;
    while here < size {
        let most = (size - here).min(PIECE as u64) as usize;
        let had = from.read(&mut piece[..most]).await?;
        let had = had.context("Your friend stopped sending it.")?;
        hash.update(&piece[..had]);
        to.write_all(&piece[..had]).await?;
        here += had as u64;
        tell(here);
    }
    to.sync_all().await?;
    let mut said = [0; HASH];
    from.read_exact(&mut said).await?;
    Ok(hash.finalize()[..] == said)
}

async fn say(to: &mut SendStream, what: &impl Serialize) -> Result<()> {
    let what = serde_json::to_vec(what)?;
    to.write_all(&(what.len() as u32).to_be_bytes()).await?;
    Ok(to.write_all(&what).await?)
}

async fn hear<T: DeserializeOwned>(from: &mut RecvStream) -> Result<T> {
    let mut size = [0; 4];
    from.read_exact(&mut size).await?;
    let size = u32::from_be_bytes(size) as usize;
    if size > LONGEST_WORD {
        bail!("That isn't a cup that this one understands.");
    }
    let mut what = vec![0; size];
    from.read_exact(&mut what).await?;
    Ok(serde_json::from_slice(&what)?)
}
