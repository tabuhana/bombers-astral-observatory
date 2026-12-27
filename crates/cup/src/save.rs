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
/// before it's whole. Without that it's gone again.
pub struct Part {
    file: PathBuf,
    part: PathBuf,
    whole: bool,
}

impl Part {
    /// Windows asks before it runs one, like with anything from the internet.
    pub fn begin(folder: &Path, name: &str) -> Result<(Self, File)> {
        let file = free(folder, &safe_name(name))?;
        let mut part = file.clone().into_os_string();
        part.push(".part");
        let part = Self {
            file,
            part: part.into(),
            whole: false,
        };
        let to = File::create(&part.part);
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
            let _ = fs::remove_file(&self.part);
            let _ = fs::remove_file(&self.file);
        }
    }
}

/// Takes the name right away, so that two at once can't get the same.
fn free(folder: &Path, name: &str) -> Result<PathBuf> {
    let whole = Path::new(name);
    let stem = whole.file_stem().unwrap_or_default().to_string_lossy();
    let end = whole.extension().map(|end| end.to_string_lossy());
    let end = end.map_or(String::new(), |end| format!(".{end}"));
    for number in 1..TRIES {
        let file = folder.join(match number {
            1 => name.to_string(),
            _ => format!("{stem} ({number}){end}"),
        });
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
}
