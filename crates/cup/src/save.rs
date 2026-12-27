//! Puts a file from somebody else on this computer.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use shared::safe_name;

const TRIES: u32 = 1000;

pub fn save(folder: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let (part, mut to) = Part::begin(folder, name)?;
    to.write_all(bytes)
        .with_context(|| format!("{} couldn't be saved", part.name()))?;
    drop(to);
    part.whole()
}

/// A file that's still coming. Never over one that's there, and never seen under its name
/// before it's whole. Without that it's gone again, unless it `stays`.
pub struct Part {
    file: PathBuf,
    part: PathBuf,
    whole: bool,
    stays: bool,
}

impl Part {
    /// Windows asks before it runs one, like with anything from the internet.
    pub fn begin(folder: &Path, name: &str) -> Result<(Self, File)> {
        let file = free(folder, &safe_name(name), None)?;
        let part = Self {
            part: part_of(&file),
            file,
            whole: false,
            stays: false,
        };
        let mut new = OpenOptions::new();
        let new = new.read(true).write(true).create(true).truncate(true);
        let to = new.open(&part.part);
        let to = to.with_context(|| format!("{} can't be saved there", part.name()))?;
        #[cfg(windows)]
        {
            let mut mark = part.part.as_os_str().to_owned();
            mark.push(":Zone.Identifier");
            // Not every disk can keep that, and a browser saves there all the same.
            let _ = fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
        }
        Ok((part, to))
    }

    /// Goes on with one that stayed.
    pub fn again(folder: &Path, name: &str, part: &Path) -> Result<(Self, File)> {
        let to = OpenOptions::new().read(true).write(true).open(part)?;
        let part = Self {
            file: free(folder, &safe_name(name), Some(part))?,
            part: part.to_path_buf(),
            whole: false,
            stays: true,
        };
        Ok((part, to))
    }

    /// Whoever calls this has to go on with it or delete it.
    pub fn stays(&mut self) -> &Path {
        self.stays = true;
        &self.part
    }

    pub fn name(&self) -> String {
        let name = self.file.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    pub fn whole(mut self) -> Result<PathBuf> {
        let named = fs::rename(&self.part, &self.file);
        named.with_context(|| format!("{} couldn't be saved", self.name()))?;
        self.whole = true;
        Ok(self.file.clone())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.whole {
            if !self.stays {
                let _ = fs::remove_file(&self.part);
            }
            let _ = fs::remove_file(&self.file);
        }
    }
}

fn part_of(file: &Path) -> PathBuf {
    let mut part = file.as_os_str().to_owned();
    part.push(".part");
    part.into()
}

/// Takes the name right away, so that two at once can't get the same. Nor one whose part
/// stayed, unless it's `mine`.
fn free(folder: &Path, name: &str, mine: Option<&Path>) -> Result<PathBuf> {
    let whole = Path::new(name);
    let stem = whole.file_stem().unwrap_or_default().to_string_lossy();
    let end = whole.extension().map(|end| end.to_string_lossy());
    let end = end.map_or(String::new(), |end| format!(".{end}"));
    for number in 1..TRIES {
        let file = folder.join(match number {
            1 => name.to_string(),
            _ => format!("{stem} ({number}){end}"),
        });
        let part = part_of(&file);
        if mine != Some(&part) && part.exists() {
            continue;
        }
        match OpenOptions::new().write(true).create_new(true).open(&file) {
            Ok(_) => return Ok(file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(error).with_context(|| format!("{name} can't be saved there"));
            }
        }
    }
    bail!("There are too many files called {name} there.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_never_leaves_its_folder_or_covers_another() {
        let folder = tempfile::tempdir().unwrap();
        let put = |name, bytes| save(folder.path(), name, bytes).unwrap();
        let first = put("..\\..\\mask.tar.gz", b"one");
        assert_eq!(first, folder.path().join("mask.tar.gz"));
        assert_eq!(
            put("mask.tar.gz", b"two"),
            folder.path().join("mask.tar (2).gz")
        );
        assert_eq!(fs::read(&first).unwrap(), b"one");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);

        #[cfg(windows)]
        {
            let mark = format!("{}:Zone.Identifier", first.display());
            assert!(fs::read_to_string(mark).unwrap().contains("ZoneId=3"));
        }
        assert!(save(&folder.path().join("gone"), "mask", b"one").is_err());
    }

    #[test]
    fn one_that_stays_is_gone_on_with_and_never_covered() {
        let folder = tempfile::tempdir().unwrap();
        let (mut part, mut to) = Part::begin(folder.path(), "mask.bin").unwrap();
        to.write_all(b"half").unwrap();
        let half = part.stays().to_path_buf();
        drop((part, to));
        assert!(half.exists() && !folder.path().join("mask.bin").exists());

        let other = save(folder.path(), "mask.bin", b"other").unwrap();
        assert_eq!(other, folder.path().join("mask (2).bin"));
        let (part, to) = Part::again(folder.path(), "mask.bin", &half).unwrap();
        drop(to);
        let whole = part.whole().unwrap();
        assert_eq!(whole, folder.path().join("mask.bin"));
        assert_eq!(fs::read(whole).unwrap(), b"half");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
    }
}
