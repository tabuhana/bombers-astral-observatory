use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use shared::{LARGEST_PICTURE, Thing, picture_type};

use crate::Cup;
use crate::local::{Answer, Ask};
use crate::profile::settled;

const SEEN: &str = "seen";

/// Whether it can be sent, or why not.
pub fn good_file(file: &Path, largest: u64) -> Result<()> {
    // `cup` could be in any folder, so half a path would mean something else.
    match fs::metadata(file).ok().filter(|_| file.is_absolute()) {
        Some(there) if there.len() > largest => {
            bail!("That's too big: {} MB at most.", largest / 1024 / 1024)
        }
        Some(there) if there.is_file() => Ok(()),
        _ => bail!("There's no file at {}.", file.display()),
    }
}

impl Cup {
    /// Puts a picture from this computer on your profile.
    pub(crate) async fn hang(&self, thing: &Thing, typed: &str) -> Result<String> {
        // The `cup` that is on reads it, from a folder of its own.
        let file = std::path::absolute(typed.trim())?;
        good_file(&file, LARGEST_PICTURE)?;
        let what = thing.word.to_string();
        match self.through(Ask::Picture { what, file }).await? {
            Answer::Picture(Some(edited)) => settled(edited)?,
            Answer::Picture(None) => {
                bail!("Astral can't take pictures right now. Try again later.")
            }
            other => bail!("cup answered something odd: {other:?}"),
        }
        self.look(thing).await
    }

    /// Opens a friend's picture the way this computer opens pictures.
    pub async fn see(&self, name: &str, thing: &Thing) -> Result<String> {
        let (friend, theirs) = self.theirs(name).await?;
        let what = thing.word;
        let mut things = theirs.things.into_iter();
        let Some(said) = things.find(|said| said.what == what) else {
            bail!("There's no {what} on {}'s profile.", friend.name);
        };
        let version = said.text;
        // It becomes the name of a file here.
        if picture_type(&version).is_none() {
            bail!("{}'s {what} is one that comes with Bombers.", friend.name);
        }
        let folder = self.empty_folder()?;
        let see = Ask::See {
            friend: friend.id,
            to: folder.join(&version),
            version: version.clone(),
        };
        match self.through(see).await? {
            Answer::Seen(true) => {}
            Answer::Seen(false) => {
                bail!("{}'s {what} can't be reached right now.", friend.name)
            }
            other => bail!("cup answered something odd: {other:?}"),
        }
        (self.show)(&folder.join(version).to_string_lossy());
        Ok(format!("{}'s {what} is open.", friend.name))
    }

    /// Only the last one looked at is ever kept.
    fn empty_folder(&self) -> Result<PathBuf> {
        self.forget_seen()?;
        let folder = self.home.folder.join(SEEN);
        fs::create_dir(&folder)?;
        Ok(folder)
    }

    pub(crate) fn forget_seen(&self) -> Result<()> {
        match fs::remove_dir_all(self.home.folder.join(SEEN)) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(error).context("the last picture you opened couldn't be deleted")
            }
            _ => Ok(()),
        }
    }
}
