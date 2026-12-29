use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, FileType};
use std::io::{Cursor, Write};
use std::path::{Component, Path};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use shared::inside;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::New;

pub struct Packed {
    pub zip: Vec<u8>,
    /// Its SHA-256, which is its name in the library.
    pub file: String,
    /// What's in it, and how big each is.
    pub files: Vec<(String, u64)>,
    pub inside: String,
}

/// The same files always make the same zip.
pub fn pack(new: &New) -> Result<Packed> {
    let folder = &new.folder;
    let mut names = BTreeSet::new();
    match &new.ships {
        None => gather(folder, "", &mut names)?,
        Some(ships) => {
            for ship in ships {
                let ship = ship.strip_suffix('/').unwrap_or(ship);
                let there = named(folder, ship)?;
                take(&folder.join(ship), ship.to_string(), there, &mut names)?;
            }
        }
    }
    if names.is_empty() {
        bail!("There's nothing in {}.", folder.display());
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut files = Vec::new();
    let mut hashes = BTreeMap::new();
    for name in names {
        let bytes = fs::read(folder.join(&name))?;
        let how = SimpleFileOptions::default().large_file(bytes.len() > u32::MAX as usize);
        zip.start_file(&name, how)?;
        zip.write_all(&bytes)?;
        hashes.insert(name.clone(), hash(&bytes));
        files.push((name, bytes.len() as u64));
    }
    let zip = zip.finish()?.into_inner();
    Ok(Packed {
        file: hash(&zip),
        inside: inside(&hashes),
        zip,
        files,
    })
}

fn hash(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn gather(folder: &Path, above: &str, names: &mut BTreeSet<String>) -> Result<()> {
    let there = fs::read_dir(folder);
    for entry in there.with_context(|| format!("There's no folder {}.", folder.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().context("a file's name can't be read")?;
        let path = format!("{above}{name}");
        take(&entry.path(), path, entry.file_type()?, names)?;
    }
    Ok(())
}

/// What a manifest names has to be in its folder, whole.
fn named(folder: &Path, ship: &str) -> Result<FileType> {
    let mut parts = Path::new(ship).components();
    let inside = parts.all(|part| matches!(part, Component::Normal(_)));
    if ship.is_empty() || !inside || ship.contains('\\') || ship.split('/').any(private) {
        bail!("{ship:?} in its manifest isn't a file or folder that can go out.");
    }
    let there = fs::symlink_metadata(folder.join(ship));
    let there = there.with_context(|| format!("Its manifest names {ship}, and that isn't there."));
    Ok(there?.file_type())
}

fn take(file: &Path, path: String, kind: FileType, names: &mut BTreeSet<String>) -> Result<()> {
    if path.rsplit('/').next().is_some_and(private) {
        bail!("{path} shouldn't go out to everybody. Take it out of the folder first.");
    }
    if kind.is_dir() {
        return gather(file, &format!("{path}/"), names);
    }
    if !kind.is_file() {
        bail!("{path} is only a link to somewhere else.");
    }
    names.insert(path);
    Ok(())
}

// What starts with a dot is for whoever made it: keys, settings, git.
fn private(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_of(folder: &Path) -> Result<Packed> {
        pack(&New {
            thing: "weather/outlines".into(),
            version: "1.0.0".into(),
            bombers: 0,
            needs: Vec::new(),
            source: None,
            folder: folder.to_path_buf(),
            ships: None,
        })
    }

    #[test]
    fn the_same_files_make_the_same_zip() {
        let packed = |second: &str| {
            let folder = tempfile::tempdir().unwrap();
            fs::create_dir(folder.path().join("art")).unwrap();
            fs::write(folder.path().join("manifest.json"), "{}").unwrap();
            fs::write(folder.path().join("art/board.png"), second).unwrap();
            all_of(folder.path()).unwrap()
        };
        let one = packed("board");

        assert_eq!(one.file, packed("board").file);
        assert_ne!(one.file, packed("other").file);
        let files = [("art/board.png", 5), ("manifest.json", 2)];
        assert_eq!(
            one.files,
            files.map(|(name, size)| (name.to_string(), size))
        );
    }

    #[test]
    fn what_is_not_for_everybody_stays_here() {
        let folder = tempfile::tempdir().unwrap();
        assert!(all_of(folder.path()).is_err());
        assert!(all_of(&folder.path().join("nowhere")).is_err());
        fs::write(folder.path().join("game.js"), "play").unwrap();
        assert!(all_of(folder.path()).is_ok());

        fs::write(folder.path().join(".env"), "").unwrap();
        let why = all_of(folder.path()).err().unwrap().to_string();
        assert!(why.starts_with(".env shouldn't"), "{why}");
    }
}
