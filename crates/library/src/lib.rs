//! Puts things in the library: packs them, seals the list, and sends both. It runs on the
//! user's PC only, where the key is.

mod manifest;
mod pack;
mod seal;

use std::fs::File;

use anyhow::{Context, Result, bail};
use bucket::Bucket;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use shared::{FILES, LARGEST_LIST, LIST, List, Sealed, Version, good_thing, good_version, newer};

pub use crate::manifest::{New, Typed};
use crate::pack::{Packed, pack};
pub use crate::seal::Seal;

const LOG: &str = "log.json";

pub struct Library {
    pub bucket: Bucket,
    pub seal: Seal,
}

/// What went up or came back, when, and who did it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub when: Timestamp,
    pub by: String,
    pub did: Did,
    pub thing: String,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Did {
    PutUp,
    TookBack,
}

/// Says what would go up, and sends nothing.
pub fn look(new: &New, say: impl Fn(&str)) -> Result<Packed> {
    if !good_thing(&new.thing) {
        let thing = &new.thing;
        bail!("{thing} isn't a good name: small letters, digits and -, with / between.");
    }
    for version in new
        .needs
        .iter()
        .map(|need| &need.version)
        .chain([&new.version])
    {
        if !good_version(version) {
            bail!("{version} isn't a good version. One looks like 6.0.0.");
        }
    }
    let packed = pack(new)?;
    say(&format!("{} {}, for everybody:", new.thing, new.version));
    for (name, size) in &packed.files {
        say(&format!("  {name}  {}", bytes(*size)));
    }
    for need in &new.needs {
        say(&format!(
            "It needs {} {} or newer.",
            need.thing, need.version
        ));
    }
    if new.bombers > 0 {
        say(&format!("It works from Bombers {}.", new.bombers));
    }
    let (files, size) = (packed.files.len(), bytes(packed.zip.len() as u64));
    say(&format!("{files} files, {size} to fetch."));
    Ok(packed)
}

impl Library {
    /// Says what it's about to put up before it does.
    pub async fn add(&self, new: New, by: &str, say: impl Fn(&str)) -> Result<String> {
        let _turn = turn()?;
        let mut list = self.list().await?;
        let packed = look(&new, say)?;
        let New {
            thing,
            version,
            bombers,
            needs,
            source,
            ..
        } = new;
        if let Some(there) = list.find(&thing, &version) {
            if there.file == packed.file {
                return Ok(format!("{thing} {version} is up already."));
            }
            bail!("There's another {thing} {version} up already. Give this one a new version.");
        }
        let up = list.things.entry(thing.clone()).or_default();
        if let Some(last) = up.last().filter(|last| !newer(&version, &last.version)) {
            bail!(
                "{thing} was at {} already. This one has to be newer.",
                last.version
            );
        }
        let file = format!("{FILES}/{}", packed.file);
        up.push(Version {
            version: version.clone(),
            file: packed.file,
            size: packed.zip.len() as u64,
            room: packed.files.iter().map(|(_, size)| size).sum(),
            bombers,
            needs,
            source,
            back: false,
        });
        if lost(&list).contains(&format!("{thing} {version}")) {
            bail!(
                "What it needs isn't in the library, or not for the same Bombers. Put that up first."
            );
        }
        self.bucket.put(&file, packed.zip).await?;
        self.publish(list, by, Did::PutUp, &thing, &version).await?;
        Ok(format!("{thing} {version} is up."))
    }

    /// The version before the newest is the newest again, or there is none any more.
    pub async fn back(&self, thing: &str, by: &str) -> Result<String> {
        let _turn = turn()?;
        let mut list = self.list().await?;
        let versions = list.things.get_mut(thing);
        let versions = versions.with_context(|| format!("There's no {thing} in the library."))?;
        let mut up = versions.iter_mut().rev().filter(|one| !one.back);
        let newest = up.next();
        let newest = newest.with_context(|| format!("{thing} was taken back already."))?;
        newest.back = true;
        let newest = newest.version.clone();
        let before = up.next().map(|one| one.version.clone());
        let lost = lost(&list);
        if !lost.is_empty() {
            let lost = lost.join(", ");
            bail!("{lost} can't do without {thing} {newest}. Nothing was changed.");
        }
        self.publish(list, by, Did::TookBack, thing, &newest)
            .await?;
        Ok(match before {
            Some(before) => {
                format!("{thing} is {before} again, and nobody gets {newest} any more.")
            }
            None => format!("Nobody gets {thing} any more: there was only {newest}."),
        })
    }

    /// Empty before anything is put up.
    pub async fn list(&self) -> Result<List> {
        let Some(sealed) = self.read::<Sealed>(LIST).await? else {
            return Ok(List::default());
        };
        let list = sealed.open(&self.seal.public());
        list.context("The library's list wasn't sealed with this PC's key. Nothing was changed.")
    }

    /// The newest last.
    pub async fn log(&self) -> Result<Vec<Entry>> {
        Ok(self.read(LOG).await?.unwrap_or_default())
    }

    async fn publish(
        &self,
        mut list: List,
        by: &str,
        did: Did,
        thing: &str,
        version: &str,
    ) -> Result<()> {
        list.number += 1;
        let list = self.seal.seal(serde_json::to_string(&list)?);
        let list = serde_json::to_vec(&list)?;
        if list.len() > LARGEST_LIST {
            bail!("The library's list would be too big for cup. Nothing was changed.");
        }
        // Written down first: one line too many is better than one that's missing.
        let mut log = self.log().await?;
        log.push(Entry {
            when: Timestamp::now(),
            by: by.to_string(),
            did,
            thing: thing.to_string(),
            version: version.to_string(),
        });
        self.bucket.put(LOG, serde_json::to_vec(&log)?).await?;
        self.bucket.put(LIST, list).await
    }

    async fn read<T: for<'a> Deserialize<'a>>(&self, file: &str) -> Result<Option<T>> {
        let Some(found) = self.bucket.get(file).await? else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_slice(&found.bytes().await?)?))
    }
}

/// Whatever is up without all it needs.
fn lost(list: &List) -> Vec<String> {
    let mut lost = Vec::new();
    for (thing, versions) in &list.things {
        for one in versions.iter().filter(|one| !one.back) {
            let whole = list.with_needs(thing, one, one.bombers, &|_, _| true);
            if whole.is_none() {
                lost.push(format!("{thing} {}", one.version));
            }
        }
    }
    lost
}

/// Two sessions at once would each forget what the other put up.
fn turn() -> Result<File> {
    let turn = File::create(std::env::temp_dir().join("bombers-library.lock"))?;
    turn.lock()?;
    Ok(turn)
}

pub fn bytes(size: u64) -> String {
    match size {
        0..1000 => format!("{size} bytes"),
        1000..1_000_000 => format!("{} KB", size / 1000),
        _ => format!("{:.1} MB", size as f64 / 1e6),
    }
}
