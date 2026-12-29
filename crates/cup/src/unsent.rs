//! What someone wrote and Astral doesn't have yet. It's on this computer's disk, so
//! that turning it off loses nothing.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use shared::Unsent;

const MOST: usize = 200;
pub const LIST: &str = "unsent.json";
pub const FILES: &str = "unsent";

#[derive(Default, Serialize, Deserialize)]
struct List {
    /// Whose they are.
    you: String,
    messages: Vec<Unsent>,
}

pub struct ToWrite {
    file: PathBuf,
    /// Copies of what goes along, so theirs can be moved or deleted.
    files: PathBuf,
    list: List,
}

impl ToWrite {
    pub fn read(folder: &Path) -> Self {
        let file = folder.join(LIST);
        let files = folder.join(FILES);
        let mut list = list(&file);
        // The folder may have been moved since.
        for copy in list.messages.iter_mut().filter_map(|one| one.file.as_mut()) {
            if let Some(name) = copy.file_name() {
                *copy = files.join(name);
            }
        }
        let here = Self { file, files, list };
        here.tidy();
        here
    }

    /// Where the copy of a file goes. A mark can be anything, and this is a file.
    pub fn place(&self, mark: &str) -> PathBuf {
        let name = Sha256::digest(mark);
        let name: String = name.iter().map(|byte| format!("{byte:02x}")).collect();
        self.files.join(name)
    }

    /// What was left when this computer went off halfway.
    fn tidy(&self) {
        let used = self.all().iter().filter_map(|one| one.file.as_deref());
        let used: HashSet<&OsStr> = used.filter_map(Path::file_name).collect();
        for there in fs::read_dir(&self.files).into_iter().flatten().flatten() {
            if !used.contains(there.file_name().as_os_str()) {
                let _ = fs::remove_file(there.path());
            }
        }
    }

    pub fn all(&self) -> &[Unsent] {
        &self.list.messages
    }

    /// Somebody else's are gone.
    pub fn belongs_to(&mut self, you: &str) -> Result<()> {
        if self.list.you == you {
            return Ok(());
        }
        self.list = List {
            you: you.to_string(),
            messages: Vec::new(),
        };
        self.keep()?;
        self.tidy();
        Ok(())
    }

    /// False when there are too many already.
    pub fn add(&mut self, one: Unsent) -> Result<bool> {
        if self.all().iter().any(|here| here.mark == one.mark) {
            return Ok(true);
        }
        if self.all().len() >= MOST {
            return Ok(false);
        }
        self.list.messages.push(one);
        let kept = self.keep();
        if kept.is_err() {
            self.list.messages.pop();
        }
        kept.map(|()| true)
    }

    /// The next to send. One whose file Astral doesn't have yet only holds up what goes
    /// to the same friend.
    pub fn next(&self, uploaded: &HashMap<String, String>) -> Option<&Unsent> {
        let mut held = HashSet::new();
        self.all().iter().find(|one| {
            if one.why.is_some() || held.contains(&one.friend) {
                return false;
            }
            let ready = one.file.is_none() || uploaded.contains_key(&one.mark);
            if !ready {
                held.insert(&one.friend);
            }
            ready
        })
    }

    /// The next whose file Astral doesn't have yet.
    pub fn to_upload(&self, uploaded: &HashMap<String, String>) -> Option<&Unsent> {
        let waits = |one: &&Unsent| {
            one.file.is_some() && one.why.is_none() && !uploaded.contains_key(&one.mark)
        };
        self.all().iter().find(waits)
    }

    pub fn forget(&mut self, mark: &str) -> Result<()> {
        self.list.messages.retain(|one| one.mark != mark);
        self.keep()?;
        // Mostly there is none.
        let _ = fs::remove_file(self.place(mark));
        Ok(())
    }

    /// Without a reason it's tried again.
    pub fn stays(&mut self, mark: &str, why: Option<String>) -> Result<()> {
        if let Some(one) = self.list.messages.iter_mut().find(|one| one.mark == mark) {
            one.why = why;
        }
        self.keep()
    }

    // Written apart first, so that a computer going off halfway leaves the old one.
    fn keep(&self) -> Result<()> {
        let new = self.file.with_extension("new");
        fs::write(&new, serde_json::to_vec(&self.list)?)?;
        Ok(fs::rename(&new, &self.file)?)
    }
}

fn list(file: &Path) -> List {
    let list = fs::read(file).ok();
    let list = list.and_then(|list| serde_json::from_slice(&list).ok());
    list.unwrap_or_default()
}

/// How many messages wait in this folder.
pub fn unsent(folder: &Path) -> usize {
    list(&folder.join(LIST)).messages.len()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn what_is_not_sent_is_still_there_later_but_only_for_who_wrote_it() {
        let none = HashMap::new();
        let folder = tempfile::tempdir().unwrap();
        let mut unsent = ToWrite::read(folder.path());
        unsent.belongs_to("anju").unwrap();
        for mark in ["1", "2", "2"] {
            assert!(unsent.add(wrote(mark)).unwrap());
        }
        unsent.stays("1", Some("no".to_string())).unwrap();

        let mut unsent = ToWrite::read(folder.path());
        unsent.belongs_to("anju").unwrap();
        assert_eq!(unsent.all().len(), 2);
        assert_eq!(unsent.next(&none).unwrap().mark, "2");
        unsent.forget("2").unwrap();
        assert!(unsent.next(&none).is_none());
        unsent.stays("1", None).unwrap();
        assert_eq!(unsent.next(&none).unwrap().mark, "1");

        unsent.belongs_to("sakon").unwrap();
        assert!(ToWrite::read(folder.path()).all().is_empty());
        for mark in 0..MOST {
            assert!(unsent.add(wrote(&mark.to_string())).unwrap());
        }
        assert!(!unsent.add(wrote("one more")).unwrap());
    }

    #[test]
    fn a_picture_holds_up_only_its_own_friend_and_leaves_with_its_message() {
        let folder = tempfile::tempdir().unwrap();
        let mut unsent = ToWrite::read(folder.path());
        unsent.belongs_to("anju").unwrap();
        let copy = unsent.place("../1");
        assert!(copy.starts_with(folder.path().join("unsent")));
        fs::create_dir(folder.path().join("unsent")).unwrap();
        fs::write(&copy, "a mask").unwrap();
        let file = Some(copy.clone());
        unsent
            .add(Unsent {
                file,
                ..wrote("../1")
            })
            .unwrap();
        unsent.add(wrote("2")).unwrap();
        let friend = "sakon".to_string();
        unsent
            .add(Unsent {
                friend,
                ..wrote("3")
            })
            .unwrap();

        let mut uploaded = HashMap::new();
        assert_eq!(unsent.next(&uploaded).unwrap().mark, "3");
        assert_eq!(unsent.to_upload(&uploaded).unwrap().mark, "../1");
        uploaded.insert("../1".to_string(), "01A.png".to_string());
        assert_eq!(unsent.next(&uploaded).unwrap().mark, "../1");
        assert!(unsent.to_upload(&uploaded).is_none());

        let left = folder.path().join("unsent").join("left");
        fs::write(&left, "half a mask").unwrap();
        let mut unsent = ToWrite::read(folder.path());
        assert!(copy.exists() && !left.exists());
        unsent.forget("../1").unwrap();
        assert!(!copy.exists());
    }
}
