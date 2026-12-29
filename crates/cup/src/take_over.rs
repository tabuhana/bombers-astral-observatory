//! Bringing what `cup` keeps on this computer into another folder.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::home::claim;
use crate::unsent::{FILES, LIST};

/// All that would be missed. Pictures that were opened are fetched again.
const THINGS: [&str; 4] = [LIST, FILES, "direct.json", "library.json"];

/// Copies into `to`, whole or not at all, and leaves `from` as it is. False when there was
/// nothing to bring, or it was brought before. Nothing may have opened `to` yet, and it
/// says no while a `cup` is on in `from`.
pub fn take_over(from: &Path, to: &Path) -> Result<bool> {
    let has = |folder: &Path| THINGS.iter().any(|thing| folder.join(thing).exists());
    if has(to) || !has(from) {
        return Ok(false);
    }
    let Some(_lock) = claim(from)? else {
        bail!("Communion is still on in {}", from.display());
    };
    let coming = to.with_extension("coming");
    gone(fs::remove_dir_all(&coming))?;
    fs::create_dir_all(&coming)?;
    for thing in THINGS {
        copy(&from.join(thing), &coming.join(thing))
            .with_context(|| format!("{thing} couldn't be copied"))?;
    }
    // One that is empty is in the way, and one that isn't was opened already.
    gone(fs::remove_dir(to)).with_context(|| format!("{} isn't empty", to.display()))?;
    fs::rename(&coming, to)?;
    Ok(true)
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    if from.is_dir() {
        fs::create_dir(to)?;
        for one in fs::read_dir(from)? {
            let one = one?;
            copy(&one.path(), &to.join(one.file_name()))?;
        }
        return Ok(());
    }
    match fs::copy(from, to) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        copied => copied?,
    };
    // On the disk before the folder gets its name.
    File::options().write(true).open(to)?.sync_all()?;
    if fs::read(from)? != fs::read(to)? {
        bail!("what was written isn't what was read");
    }
    Ok(())
}

fn gone(went: std::io::Result<()>) -> std::io::Result<()> {
    match went {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        went => went,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Home;
    use crate::unsent::{ToWrite, unsent};
    use shared::Unsent;

    fn wrote(mark: &str) -> Unsent {
        Unsent {
            mark: mark.to_string(),
            friend: "kafei".to_string(),
            words: "dinner?".to_string(),
            reply: None,
            file: None,
            name: None,
            why: None,
        }
    }

    #[test]
    fn what_was_not_sent_comes_along_with_its_files_once() {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("old"), folder.path().join("new"));
        assert!(!take_over(&from, &to).unwrap(), "there was nothing");

        fs::create_dir_all(from.join(FILES)).unwrap();
        fs::write(from.join("library.json"), "{}").unwrap();
        fs::create_dir(from.join("seen")).unwrap();
        let mut old = ToWrite::read(&from);
        old.belongs_to("anju").unwrap();
        let copy = old.place("1");
        fs::write(&copy, "a mask").unwrap();
        let file = Some(copy.clone());
        old.add(Unsent { file, ..wrote("1") }).unwrap();

        // Left behind by a try that broke off.
        fs::create_dir_all(to.with_extension("coming").join(FILES)).unwrap();
        fs::create_dir(&to).unwrap();
        assert!(take_over(&from, &to).unwrap());
        assert!(copy.exists() && !to.join("seen").exists());
        fs::remove_dir_all(&from).unwrap();
        assert_eq!(unsent(&to), 1);
        let mut new = ToWrite::read(&to);
        let file = new.all()[0].file.clone().unwrap();
        assert!(file.starts_with(&to));
        assert_eq!(fs::read(file).unwrap(), b"a mask");

        new.forget("1").unwrap();
        fs::create_dir_all(&from).unwrap();
        fs::write(from.join(LIST), "older").unwrap();
        assert!(!take_over(&from, &to).unwrap(), "brought twice");
        assert_eq!(unsent(&to), 0);
    }

    #[test]
    fn nothing_moves_while_one_is_on_or_over_another() {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("old"), folder.path().join("new"));
        let home = Home::new(from.clone(), "https://astral.example.com").unwrap();
        fs::write(from.join(LIST), "{}").unwrap();

        let on = home.claim().unwrap();
        assert!(take_over(&from, &to).is_err() && !to.exists());
        drop(on);
        fs::create_dir(&to).unwrap();
        fs::write(to.join("cup.lock"), "").unwrap();
        assert!(take_over(&from, &to).is_err() && !to.join(LIST).exists());
        fs::remove_file(to.join("cup.lock")).unwrap();
        assert!(take_over(&from, &to).unwrap());
    }
}
