//! Puts things in the library: packs them, seals the list, and sends both. It runs on the
//! user's PC only, where the key is.

mod manifest;
mod offer;
mod pack;
mod seal;
mod spare;

use std::collections::BTreeSet;
use std::fs::File;

use anyhow::{Context, Result, bail};
use bucket::Bucket;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use shared::{FILES, LARGEST_LIST, LIST, List, Sealed, Version, good_thing, good_version, newer};

pub use crate::manifest::{New, Typed};
pub use crate::offer::{Signed, UPDATE_KEY};
use crate::pack::{Packed, pack};
pub use crate::seal::Seal;
pub use crate::spare::go_over;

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
    Deleted,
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
            if there.file == packed.file && !there.back {
                return Ok(format!("{thing} {version} is up already."));
            }
            bail!("There was a {thing} {version} already. Give this one a new version.");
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
            inside: packed.inside,
            bombers,
            needs,
            source,
            back: false,
            gone: false,
        });
        if lost(&list).contains(&format!("{thing} {version}")) {
            bail!(
                "What it needs isn't in the library, or not for the same Bombers. Put that up first."
            );
        }
        self.bucket.put(&file, packed.zip).await?;
        let up = [(thing.clone(), version.clone())];
        self.publish(list, by, Did::PutUp, &up).await?;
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
        let back = [(thing.to_string(), newest.clone())];
        self.publish(list, by, Did::TookBack, &back).await?;
        Ok(match before {
            Some(before) => {
                format!("{thing} is {before} again, and nobody gets {newest} any more.")
            }
            None => format!("Nobody gets {thing} any more: there was only {newest}."),
        })
    }

    /// Deletes a version's file for good. Without `by` it only says what would go.
    pub async fn delete(
        &self,
        (thing, version): (&str, &str),
        by: Option<&str>,
        say: impl Fn(&str),
    ) -> Result<String> {
        let _turn = turn()?;
        let before = self.list().await?;
        let one = before.find(thing, version);
        let one = one.with_context(|| format!("There's no {thing} {version} in the library."))?;
        let mut list = before.clone();
        let mut going = Vec::new();
        for (name, versions) in &mut list.things {
            for same in versions.iter_mut().filter(|same| same.file == one.file) {
                (same.back, same.gone) = (true, true);
                going.push((name.clone(), same.version.clone()));
            }
        }
        let lost = lost(&list);
        if !lost.is_empty() {
            let lost = lost.join(", ");
            bail!("{lost} can't do without {thing} {version}. Nothing was deleted.");
        }

        say(&format!(
            "One file of {}, for good. It is:",
            bytes(one.size)
        ));
        for (name, version) in &going {
            say(&format!("  {name} {version}"));
        }
        for name in going.iter().map(|(name, _)| name).collect::<BTreeSet<_>>() {
            let (was, is) = (newest(&before, name), newest(&list, name));
            match is {
                _ if was == is => {}
                Some(is) => say(&format!("After that, {name} is {is} again.")),
                None => say(&format!("After that, nobody gets {name} any more.")),
            }
        }
        say("Whoever has it on their PC already keeps it.");
        let Some(by) = by else {
            return Ok("Nothing was deleted.".to_string());
        };
        // Again after the bucket failed: only the file is left to do.
        if list != before {
            self.publish(list, by, Did::Deleted, &going).await?;
        }
        let deleted = self.bucket.delete(&format!("{FILES}/{}", one.file)).await;
        deleted.context("Nobody gets it any more, but its file is still there. Try again.")?;
        Ok("It's deleted.".to_string())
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
        what: &[(String, String)],
    ) -> Result<()> {
        list.number += 1;
        let list = self.sealed(&list)?;
        self.note(by, did, what).await?;
        self.bucket.put(LIST, list).await
    }

    /// Written down first: one line too many is better than one that's missing.
    async fn note(&self, by: &str, did: Did, what: &[(String, String)]) -> Result<()> {
        let mut log = self.log().await?;
        let when = Timestamp::now();
        log.extend(what.iter().map(|(thing, version)| Entry {
            when,
            by: by.to_string(),
            did,
            thing: thing.clone(),
            version: version.clone(),
        }));
        self.bucket.put(LOG, serde_json::to_vec(&log)?).await
    }

    fn sealed(&self, list: &List) -> Result<Vec<u8>> {
        let list = self.seal.seal(serde_json::to_string(list)?);
        let list = serde_json::to_vec(&list)?;
        if list.len() > LARGEST_LIST {
            bail!("The library's list would be too big for cup. Nothing was changed.");
        }
        Ok(list)
    }

    async fn read<T: for<'a> Deserialize<'a>>(&self, file: &str) -> Result<Option<T>> {
        let Some(found) = self.bucket.get(file).await? else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_slice(&found.bytes().await?)?))
    }
}

/// What's in it, a line for each version.
pub fn lines(list: &List) -> Vec<String> {
    let mut lines = Vec::new();
    for (thing, versions) in &list.things {
        for one in versions.iter().rev() {
            let back = match (one.gone, one.back) {
                (true, _) => ", deleted",
                (_, true) => ", taken back",
                _ => "",
            };
            let (version, size) = (&one.version, bytes(one.size));
            lines.push(format!(
                "{thing} {version}  {size}, from Bombers {}{back}",
                one.bombers
            ));
        }
    }
    lines
}

fn newest<'a>(list: &'a List, thing: &str) -> Option<&'a str> {
    let picks = list.picks(thing, u32::MAX).ok()?;
    Some(&picks[0].version)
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
