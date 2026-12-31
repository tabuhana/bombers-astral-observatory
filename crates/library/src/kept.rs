//! The two things only this PC has, in its own password store: the key that seals, and the
//! one that may write to the bucket. Neither is ever shown.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, bail};
use bucket::Bucket;
use keyring::{Entry, Error};
use library::{Library, Seal, go_over};
use serde::{Deserialize, Serialize};
use shared::{LIST, LibraryKeys, new_secret};
use url::Url;

use crate::disk::leaves_this_pc;
use crate::hidden::hidden;

const STORE: &str = "bombers-library";
const SEAL: &str = "seal";
const BUCKET: &str = "bucket";
const NAME: &str = "astral-library";

#[derive(Serialize, Deserialize)]
struct Way {
    place: Url,
    id: String,
    secret: String,
}

impl Way {
    fn open(self) -> Result<Bucket> {
        Bucket::new(self.place, self.id, self.secret)
    }
}

pub fn library() -> Result<Library> {
    let seal = seal()?;
    Ok(Library {
        bucket: bucket()?,
        seal,
    })
}

fn bucket() -> Result<Bucket> {
    let way = load(BUCKET)?;
    let way = way.context("This PC can't reach the library's bucket. Type: library bucket")?;
    let way: Way = serde_json::from_str(&way)
        .ok()
        .context("the bucket's key can't be read")?;
    way.open()
}

fn seal() -> Result<Seal> {
    let secret = load(SEAL)?.context(
        "This PC has no key for the library. Type library key, and where its copy goes.",
    )?;
    Seal::new(&secret)
}

pub fn public_half() -> Result<String> {
    said(&seal()?)
}

/// Makes the key, and writes the one copy there is of it.
pub fn make_key(copy: &Path) -> Result<String> {
    no_key_yet()?;
    let secret = write_new(copy)?;
    save(SEAL, &secret)?;
    said(&Seal::new(&secret)?)
}

/// Makes the spare. What it writes is all there is of it.
pub fn make_spare(copy: &Path) -> Result<String> {
    leaves_this_pc(copy)?;
    let public = Seal::new(&write_new(copy)?)?.public();
    Ok(format!(
        "The spare is in {}, and nowhere else. Keep it away from this PC. The half that goes \
         into cup, and is no secret:\n{public}",
        copy.display()
    ))
}

/// From then on the spare is this PC's key.
pub async fn use_spare(copy: &Path, for_good: bool) -> Result<String> {
    let secret = fs::read_to_string(copy).context("The spare can't be read.")?;
    let keys = LibraryKeys::built_in();
    let say = |line: &str| println!("{line}");
    let went = go_over(bucket()?, &keys, Seal::new(&secret)?, for_good, say).await?;
    if !went {
        return Ok("Nothing was changed. Take back what shouldn't be there first.".to_string());
    }
    save(SEAL, secret.trim())?;
    Ok(
        "Everything is sealed with the spare now, and it's this PC's key. The next Bombers \
        needs a new spare."
            .to_string(),
    )
}

fn write_new(copy: &Path) -> Result<String> {
    let secret = new_secret()?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(copy);
    let file = file
        .as_mut()
        .map_err(|error| anyhow::anyhow!("The copy can't be written: {error}. No key was made."))?;
    file.write_all(secret.as_bytes())?;
    file.sync_all()?;
    Ok(secret)
}

/// Takes the key from its copy, on a new PC.
pub fn take_key(copy: &Path) -> Result<String> {
    no_key_yet()?;
    let secret = fs::read_to_string(copy).context("The copy can't be read.")?;
    let seal = Seal::new(&secret)?;
    save(SEAL, secret.trim())?;
    said(&seal)
}

fn said(seal: &Seal) -> Result<String> {
    Ok(format!(
        "This PC has the library's key. The half that goes into cup, and is no secret:\n{}",
        seal.public()
    ))
}

// Another key would close the library for every Bombers there is.
fn no_key_yet() -> Result<()> {
    if load(SEAL)?.is_some() {
        bail!("This PC has the library's key already.");
    }
    Ok(())
}

pub async fn take_bucket() -> Result<String> {
    let place = crate::ask("The S3 endpoint (starts with https://): ")?;
    let id = crate::ask("Access Key ID: ")?;
    let secret = hidden("Secret Access Key (it won't show): ")?;
    let place = Url::parse(place.trim()).ok();
    let place = place.filter(|place| {
        let host = place.host_str().unwrap_or_default();
        place.scheme() == "https" && host.ends_with(".r2.cloudflarestorage.com")
    });
    let mut place = place.context("That endpoint doesn't look right. Nothing was saved.")?;
    place.set_path(NAME);
    let way = Way {
        place,
        id: id.trim().to_string(),
        secret: secret.trim().to_string(),
    };
    let kept = serde_json::to_string(&way)?;
    let bucket = way.open()?;
    let works = async {
        bucket.put("try", b"a try".to_vec()).await?;
        bucket.delete("try").await?;
        bucket.get(LIST).await
    };
    let works = works.await;
    works.context(format!(
        "That key can't write to {NAME}. Nothing was saved."
    ))?;
    save(BUCKET, &kept)?;
    Ok(format!("This PC can put things in {NAME} now."))
}

fn load(what: &str) -> Result<Option<String>> {
    match entry(what)?.get_password() {
        Ok(kept) => Ok(Some(kept)),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(error).context("this PC's password store can't be read"),
    }
}

fn save(what: &str, kept: &str) -> Result<()> {
    let saved = entry(what)?.set_password(kept);
    saved.context("this PC's password store didn't take it")
}

fn entry(what: &str) -> Result<Entry> {
    if let Err(error) = Entry::store_status() {
        bail!("this PC's password store can't be used: {error}");
    }
    Ok(Entry::new(STORE, what)?)
}
