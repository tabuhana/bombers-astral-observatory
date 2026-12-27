//! A file from one computer to the other. What the other side says is a stranger's word:
//! it can only put a file where this side made room for it, and only as much as it said.

use std::fs;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use quinn::{RecvStream, SendStream};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use crate::save::Part;
use crate::straight::Way;

const LONGEST_WORD: usize = 4 * 1024;
const AT_ONCE: usize = 256 * 1024;
/// After each of these both sides compare all that has gone so far. After a break it goes
/// on from the last one.
const PIECE: u64 = 16 * 1024 * 1024;
const HASH: usize = 32;
const STOPPED: &str = "Your friend stopped it.";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Offer {
    /// The same for the same file, also after a break.
    pub mark: String,
    pub name: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Answer {
    /// This much is there already, and this is its hash.
    From {
        here: u64,
        hash: [u8; HASH],
    },
    /// It can't be saved there: no room, most of the time.
    CantSave,
    /// What came isn't what was sent.
    Broken,
    Whole,
}

impl Answer {
    fn refuses(&self) -> Result<()> {
        match self {
            Self::From { .. } | Self::Whole => Ok(()),
            Self::CantSave => bail!("Your friend's computer can't save it. It may be full."),
            Self::Broken => bail!("It didn't arrive whole."),
        }
    }
}

/// `tell` hears how much is there. It goes only as fast as the friend's disk takes it.
pub async fn send(way: &Way, file: &Path, mark: &str, tell: &(dyn Fn(u64) + Sync)) -> Result<()> {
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
    let mark = mark.to_string();

    let (mut to, mut back) = way.connection.open_bi().await?;
    say(&mut to, &Offer { mark, name, size }).await?;
    let answer: Answer = hear(&mut back).await.context(STOPPED)?;
    answer.refuses()?;
    let Answer::From { here, hash } = answer else {
        bail!(STOPPED);
    };
    // It may have been changed meanwhile, and then it starts again.
    let mut so_far = So::far(&mut from, here.min(size)).await?;
    if so_far.here != here || so_far.hash() != hash {
        so_far = So::far(&mut from, 0).await?;
    }
    say(&mut to, &so_far.here).await?;
    tell(so_far.here);

    let sent = pour(&mut from, &mut to, size, so_far, tell).await;
    if let Err(error) = &sent
        && !error.is::<quinn::WriteError>()
    {
        // Otherwise it would look like the end of it.
        let _ = to.reset(0_u8.into());
        return sent;
    }
    // Why they stopped taking it says more than that they did.
    let answer: Answer = hear(&mut back).await.context(STOPPED)?;
    answer.refuses().and(sent)
}

/// How much has gone, and what it was.
struct So {
    here: u64,
    of: Sha256,
}

impl So {
    /// Leaves the file at the place where it goes on.
    async fn far(file: &mut File, here: u64) -> Result<Self> {
        file.seek(SeekFrom::Start(0)).await?;
        let mut so = Self {
            here: 0,
            of: Sha256::new(),
        };
        let mut some = vec![0; AT_ONCE];
        while so.here < here {
            let had = file.read(&mut some[..so.most(here)]).await?;
            if had == 0 {
                bail!("The file got shorter.");
            }
            so.goes_on(&some[..had]);
        }
        Ok(so)
    }

    fn goes_on(&mut self, some: &[u8]) {
        self.of.update(some);
        self.here += some.len() as u64;
    }

    fn hash(&self) -> [u8; HASH] {
        self.of.clone().finalize().into()
    }

    fn most(&self, end: u64) -> usize {
        (end - self.here).min(AT_ONCE as u64) as usize
    }

    fn piece_ends(&self, size: u64) -> u64 {
        ((self.here / PIECE + 1) * PIECE).min(size)
    }
}

async fn pour(
    from: &mut File,
    to: &mut SendStream,
    size: u64,
    mut so: So,
    tell: &(dyn Fn(u64) + Sync),
) -> Result<()> {
    let mut some = vec![0; AT_ONCE];
    loop {
        let end = so.piece_ends(size);
        while so.here < end {
            let had = from.read(&mut some[..so.most(end)]).await?;
            if had == 0 {
                bail!("The file got shorter while it was sent.");
            }
            so.goes_on(&some[..had]);
            to.write_all(&some[..had]).await?;
            tell(so.here);
        }
        to.write_all(&so.hash()).await?;
        if so.here == size {
            return Ok(to.finish()?);
        }
    }
}

/// A file that the friend wants to send.
pub struct Offered {
    pub offer: Offer,
    back: SendStream,
    from: RecvStream,
}

impl Offered {
    /// Waits for the next one.
    pub async fn next(way: &Way) -> Result<Self> {
        let (back, mut from) = way.connection.accept_bi().await?;
        let offer = hear(&mut from).await?;
        Ok(Self { offer, back, from })
    }

    pub async fn cant_save(mut self) {
        if say(&mut self.back, &Answer::CantSave).await.is_ok() {
            self.is_heard().await;
        }
    }

    /// `here` is how much of it was in the part already. `tell` hears how much is there,
    /// and `kept` how much of that would be after a break.
    pub async fn take(
        &mut self,
        part: Part,
        to: fs::File,
        here: u64,
        tell: &(dyn Fn(u64) + Sync),
        kept: &(dyn Fn(u64) + Sync),
    ) -> Result<PathBuf> {
        let mut to = File::from_std(to);
        // Not there after all, so all of it comes again.
        let so = match So::far(&mut to, here).await {
            Ok(so) => so,
            Err(_) => So::far(&mut to, 0).await?,
        };
        let (here, hash) = (so.here, so.hash());
        say(&mut self.back, &Answer::From { here, hash }).await?;
        let agreed: u64 = hear(&mut self.from).await?;
        let so = match agreed == here {
            true => so,
            false => So::far(&mut to, 0).await?,
        };
        kept(so.here);
        tell(so.here);

        let filled = self.fill(&mut to, so, tell, kept).await;
        drop(to.into_std().await);
        let (answer, went) = match filled {
            Ok(true) => match part.whole() {
                Ok(file) => (Answer::Whole, Ok(file)),
                Err(error) => (Answer::CantSave, Err(error)),
            },
            Ok(false) => {
                let broken = anyhow!("It didn't arrive whole, so it wasn't kept.");
                (Answer::Broken, Err(broken))
            }
            Err(error) => (Answer::CantSave, Err(error)),
        };
        let _ = say(&mut self.back, &answer).await;
        went
    }

    /// Whoever closes the way before this takes the last answer along.
    pub async fn is_heard(mut self) {
        if self.back.finish().is_ok() {
            let _ = self.back.stopped().await;
        }
    }

    /// Whether it's what was sent.
    async fn fill(
        &mut self,
        to: &mut File,
        mut so: So,
        tell: &(dyn Fn(u64) + Sync),
        kept: &(dyn Fn(u64) + Sync),
    ) -> Result<bool> {
        let mut some = vec![0; AT_ONCE];
        let size = self.offer.size;
        loop {
            let end = so.piece_ends(size);
            while so.here < end {
                let had = self.from.read(&mut some[..so.most(end)]).await;
                let had = had.context(STOPPED)?.context(STOPPED)?;
                so.goes_on(&some[..had]);
                to.write_all(&some[..had]).await?;
                tell(so.here);
            }
            let mut theirs = [0; HASH];
            let said = self.from.read_exact(&mut theirs).await;
            said.context(STOPPED)?;
            if so.hash() != theirs {
                return Ok(false);
            }
            to.flush().await?;
            to.sync_data().await?;
            kept(so.here);
            if so.here == size {
                return Ok(true);
            }
        }
    }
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
