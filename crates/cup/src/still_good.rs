//! Checking something from the library once more, right before it is used. Bombers does
//! that with a new version of itself.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use shared::{LibraryKeys, Need, inside};

use crate::Home;
use crate::get::{SEEN, hash_of, open};

/// Whether `folder` holds exactly what was sealed as this version, and that wasn't taken
/// back. It asks nobody: the list is the last that `get` saw.
pub fn still_good(home: &Home, keys: &LibraryKeys, one: &Need, folder: &Path) -> Result<bool> {
    let list = fs::read_to_string(home.folder.join(SEEN))?;
    let opened = open(&list, keys).context("The library's list isn't what it should be.")?;
    let Some(sealed) = opened.list.find(&one.thing, &one.version) else {
        return Ok(false);
    };
    let mut files = BTreeMap::new();
    gather(folder, "", &mut files)?;
    Ok(!sealed.back && inside(&files) == sealed.inside)
}

fn gather(folder: &Path, above: &str, files: &mut BTreeMap<String, String>) -> Result<()> {
    for one in fs::read_dir(folder)? {
        let one = one?;
        let name = one.file_name();
        let name = name.to_str().context("a file's name can't be read")?;
        let path = format!("{above}{name}");
        let kind = one.file_type()?;
        if kind.is_dir() {
            gather(&one.path(), &format!("{path}/"), files)?;
        } else if kind.is_file() {
            files.insert(path, hash_of(&one.path())?);
        } else {
            bail!("{path} is only a link to somewhere else");
        }
    }
    Ok(())
}
