//! What isn't through yet, on this computer's disk, so that it goes on after a break and
//! after this computer was off.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Half a file that nobody goes on with is only in the way.
const STAYS: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Default, Serialize, Deserialize)]
struct List {
    /// Whose they are.
    you: String,
    out: Vec<Out>,
    into: Vec<Into>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Out {
    pub friend: String,
    pub mark: String,
    pub file: PathBuf,
    since: u64,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Into {
    pub friend: String,
    pub mark: String,
    pub part: PathBuf,
    pub size: u64,
    /// How much of the part is good.
    pub here: u64,
    since: u64,
}

pub struct Kept {
    file: PathBuf,
    list: List,
}

impl Kept {
    pub fn read(folder: &Path) -> Self {
        let file = folder.join("direct.json");
        let list = fs::read(&file).ok();
        let list = list.and_then(|list| serde_json::from_slice(&list).ok());
        let list = list.unwrap_or_default();
        let mut here = Self { file, list };
        here.only(|_, _, since| now().saturating_sub(since) < STAYS.as_secs());
        here
    }

    /// Somebody else's are gone.
    pub fn belongs_to(&mut self, you: &str) {
        if self.list.you != you {
            let nobodys = self.list.you.is_empty();
            self.list.you = you.to_string();
            self.only(|_, _, _| nobodys);
        }
    }

    pub fn sends(&mut self, friend: &str, mark: &str, file: PathBuf) {
        self.list.out.push(Out {
            friend: friend.to_string(),
            mark: mark.to_string(),
            file,
            since: now(),
        });
        self.keep();
    }

    pub fn out(&self, friend: &str) -> impl Iterator<Item = &Out> {
        let theirs = move |one: &&Out| one.friend == friend;
        self.list.out.iter().filter(theirs)
    }

    pub fn takes(&mut self, friend: &str, mark: &str, part: &Path, size: u64) {
        self.list.into.push(Into {
            friend: friend.to_string(),
            mark: mark.to_string(),
            part: part.to_path_buf(),
            size,
            here: 0,
            since: now(),
        });
        self.keep();
    }

    pub fn coming(&self, friend: &str, mark: &str) -> Option<&Into> {
        let is = |one: &&Into| one.friend == friend && one.mark == mark;
        self.list.into.iter().find(is)
    }

    pub fn reached(&mut self, friend: &str, mark: &str, here: u64) {
        let is = |one: &&mut Into| one.friend == friend && one.mark == mark;
        if let Some(one) = self.list.into.iter_mut().find(is) {
            one.here = here;
            one.since = now();
        }
        self.keep();
    }

    pub fn forget(&mut self, friend: &str, mark: &str) {
        self.only(|whose, which, _| (whose, which) != (friend, mark));
    }

    pub fn forget_friend(&mut self, friend: &str) {
        self.only(|whose, _, _| whose != friend);
    }

    fn only(&mut self, stays: impl Fn(&str, &str, u64) -> bool) {
        let List { out, into, .. } = &mut self.list;
        out.retain(|one| stays(&one.friend, &one.mark, one.since));
        into.retain(|one| {
            let stays = stays(&one.friend, &one.mark, one.since);
            if !stays {
                // A whole one has its own name already.
                let _ = fs::remove_file(&one.part);
            }
            stays
        });
        self.keep();
    }

    // Written apart first, so that a computer going off halfway leaves the old one. Without
    // it only going on after a break is lost, so nothing stops for that.
    fn keep(&self) {
        let new = self.file.with_extension("new");
        let written = serde_json::to_vec(&self.list).expect("only words and numbers");
        let _ = fs::write(&new, written).and_then(|()| fs::rename(&new, &self.file));
    }
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| now.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_a_file_stays_for_a_week_and_only_for_who_took_it() {
        let folder = tempfile::tempdir().unwrap();
        let part = |name: &str| {
            let part = folder.path().join(name);
            fs::write(&part, "half").unwrap();
            part
        };
        let (new, old) = (part("new.part"), part("old.part"));
        let mut kept = Kept::read(folder.path());
        kept.belongs_to("anju");
        kept.takes("kafei", "1", &new, 9);
        kept.reached("kafei", "1", 4);
        kept.takes("kafei", "2", &old, 9);
        kept.list.into[1].since = 0;
        kept.sends("kafei", "3", folder.path().join("mask"));

        let mut kept = Kept::read(folder.path());
        kept.belongs_to("anju");
        assert_eq!(kept.coming("kafei", "1").unwrap().here, 4);
        assert!(kept.coming("sakon", "1").is_none());
        assert_eq!(kept.out("kafei").count(), 1);
        assert!(new.exists());

        kept.list.into[0].since = 0;
        kept.keep();
        let mut kept = Kept::read(folder.path());
        assert!(!new.exists() && kept.coming("kafei", "1").is_none());
        kept.belongs_to("sakon");
        assert_eq!(kept.out("kafei").count(), 0);
        let _ = old;
    }
}
