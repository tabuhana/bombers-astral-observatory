//! Puts a file from somebody else on this computer.

use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use shared::safe_name;

const TRIES: u32 = 1000;

/// Never over a file that's there, and never seen under its name before it's whole.
/// Windows asks before it runs one, like with anything from the internet.
pub fn save(folder: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let name = safe_name(name);
    let file = free(folder, &name)?;
    let mut part = file.clone().into_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    let saved = write(&part, bytes).and_then(|()| Ok(fs::rename(&part, &file)?));
    if saved.is_err() {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&file);
    }
    saved.with_context(|| format!("{name} couldn't be saved"))?;
    Ok(file)
}

fn write(part: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(part, bytes)?;
    #[cfg(windows)]
    {
        let mut mark = part.as_os_str().to_owned();
        mark.push(":Zone.Identifier");
        // Not every disk can keep that, and a browser saves there all the same.
        let _ = fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    Ok(())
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
