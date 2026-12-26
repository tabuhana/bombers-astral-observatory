//! What someone wrote and Astral doesn't have yet. It's on this computer's disk, so
//! that turning it off loses nothing.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use shared::Unsent;

const MOST: usize = 200;

#[derive(Default, Serialize, Deserialize)]
struct List {
    /// Whose they are.
    you: String,
    messages: Vec<Unsent>,
}

pub struct ToWrite {
    file: PathBuf,
    list: List,
}

impl ToWrite {
    pub fn read(folder: &Path) -> Self {
        let file = folder.join("unsent.json");
        let list = fs::read(&file).ok();
        let list = list.and_then(|list| serde_json::from_slice(&list).ok());
        let list = list.unwrap_or_default();
        Self { file, list }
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
        self.keep()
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

    /// The next to send.
    pub fn next(&self) -> Option<&Unsent> {
        self.all().iter().find(|one| one.why.is_none())
    }

    pub fn forget(&mut self, mark: &str) -> Result<()> {
        self.list.messages.retain(|one| one.mark != mark);
        self.keep()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn wrote(mark: &str) -> Unsent {
        Unsent {
            mark: mark.to_string(),
            friend: "kafei".to_string(),
            words: "dinner?".to_string(),
            reply: None,
            why: None,
        }
    }

    #[test]
    fn what_is_not_sent_is_still_there_later_but_only_for_who_wrote_it() {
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
        assert_eq!(unsent.next().unwrap().mark, "2");
        unsent.forget("2").unwrap();
        assert!(unsent.next().is_none());
        unsent.stays("1", None).unwrap();
        assert_eq!(unsent.next().unwrap().mark, "1");

        unsent.belongs_to("sakon").unwrap();
        assert!(ToWrite::read(folder.path()).all().is_empty());
        for mark in 0..MOST {
            assert!(unsent.add(wrote(&mark.to_string())).unwrap());
        }
        assert!(!unsent.add(wrote("one more")).unwrap());
    }
}
