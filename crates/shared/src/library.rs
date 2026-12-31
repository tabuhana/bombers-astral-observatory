//! What is the same for everybody: games, Fuse, and whatever Bombers fetches when it's
//! first used. The list of it is sealed on the user's PC with a key Astral never has.

use std::collections::BTreeMap;

use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::fingerprint;

/// The `Sealed` list, and with a file's name after it, that file.
pub const LIBRARY: &str = "/library";
/// The list's name in its bucket, and where the files are.
pub const LIST: &str = "list.json";
pub const FILES: &str = "files";
/// The public half of the key, and no secret. With another one here, nobody's Bombers
/// takes anything from the library until it has a newer `cup`.
pub const LIBRARY_KEY: &str = "MKv6KTHZEfYTjz33Xzx1HluoJcHhcuY3XKYinNGQzqE";
/// The same of the spare, which is on no PC: only the user has it, for when the one above is
/// lost or somebody else has it. None from when it was used until they made another.
pub const SPARE_KEY: Option<&str> = Some("Dg8RR37RXwGpb83flb2oez-dj3htSplsl08Zamcx1L4");
/// How big the list can be.
pub const LARGEST_LIST: usize = 4 * 1024 * 1024;

/// Kept as the text that was sealed, so it can't be read one way and checked another.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sealed {
    pub list: String,
    pub seal: String,
}

impl Sealed {
    /// None when it isn't what was sealed.
    pub fn open(&self, key: &str) -> Option<List> {
        let key = BASE64_URL_SAFE_NO_PAD.decode(key).ok()?;
        let seal = BASE64_URL_SAFE_NO_PAD.decode(&self.seal).ok()?;
        let key = UnparsedPublicKey::new(&ED25519, key);
        key.verify(self.list.as_bytes(), &seal).ok()?;
        serde_json::from_str(&self.list).ok()
    }

    pub fn open_with(&self, keys: &LibraryKeys) -> Option<Opened> {
        let spare = keys.spare.as_deref().and_then(|spare| self.open(spare));
        let by_spare = spare.is_some();
        let list = spare.or_else(|| self.open(&keys.key))?;
        Some(Opened { by_spare, list })
    }
}

/// The public halves of the two keys.
#[derive(Debug, Clone, Serialize)]
pub struct LibraryKeys {
    pub key: String,
    pub spare: Option<String>,
}

impl LibraryKeys {
    pub fn built_in() -> Self {
        Self {
            key: LIBRARY_KEY.to_string(),
            spare: SPARE_KEY.map(str::to_string),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    pub by_spare: bool,
    pub list: List,
}

impl Opened {
    /// The spare comes before any number: whoever has the other key can seal any number.
    pub fn older_than(&self, other: &Self) -> bool {
        (self.by_spare, self.list.number) < (other.by_spare, other.list.number)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    /// One more every time, so nobody can be handed an older list.
    pub number: u64,
    /// Each thing's versions, the newest last.
    pub things: BTreeMap<String, Vec<Version>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub version: String,
    /// The SHA-256 of the zip, which is also its name.
    pub file: String,
    /// The zip's size.
    pub size: u64,
    /// The size of what's in it.
    pub room: u64,
    /// What `inside` says of its files, so that they can be checked again later.
    #[serde(default)]
    pub inside: String,
    /// The oldest Bombers it works with.
    pub bombers: u32,
    /// The oldest of each that works with it.
    pub needs: Vec<Need>,
    /// Where its source is, when its licence asks for that.
    pub source: Option<String>,
    /// Taken back, so nobody new gets it.
    #[serde(default)]
    pub back: bool,
    /// Its file is deleted too. It stays named, so its number is never used again.
    #[serde(default)]
    pub gone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Need {
    pub thing: String,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    NotThere,
    NewerBombers,
}

/// The same for the same files only. Each has its path, with `/`, and its SHA-256.
pub fn inside(files: &BTreeMap<String, String>) -> String {
    let all: String = files
        .iter()
        .map(|(path, hash)| format!("{hash} {path}\n"))
        .collect();
    fingerprint(all)
}

impl List {
    pub fn find(&self, thing: &str, version: &str) -> Option<&Version> {
        let versions = self.things.get(thing)?;
        versions.iter().find(|one| one.version == version)
    }

    /// Every version this Bombers can use, the newest first.
    pub fn picks(&self, thing: &str, bombers: u32) -> Result<Vec<&Version>, Missing> {
        let versions = self.things.get(thing).ok_or(Missing::NotThere)?;
        let mut there: Vec<_> = versions.iter().rev().filter(|one| !one.back).collect();
        if there.is_empty() {
            return Err(Missing::NotThere);
        }
        there.retain(|one| one.bombers <= bombers);
        match there.is_empty() {
            true => Err(Missing::NewerBombers),
            false => Ok(there),
        }
    }

    /// This one and the newest of all it needs, itself last. `good` says which may be
    /// used. None when something it needs isn't there.
    pub fn with_needs<'a>(
        &'a self,
        thing: &'a str,
        version: &'a Version,
        bombers: u32,
        good: &dyn Fn(&str, &Version) -> bool,
    ) -> Option<Vec<(&'a str, &'a Version)>> {
        let mut all = Vec::new();
        let gather = Gather {
            list: self,
            bombers,
            good,
        };
        gather.add(thing, version, &mut Vec::new(), &mut all)?;
        Some(all)
    }
}

struct Gather<'a, 'b> {
    list: &'a List,
    bombers: u32,
    good: &'b dyn Fn(&str, &Version) -> bool,
}

impl<'a> Gather<'a, '_> {
    fn add(
        &self,
        thing: &'a str,
        version: &'a Version,
        above: &mut Vec<&'a str>,
        all: &mut Vec<(&'a str, &'a Version)>,
    ) -> Option<()> {
        if above.contains(&thing) {
            return None;
        }
        above.push(thing);
        for need in &version.needs {
            if all
                .iter()
                .any(|(there, one)| *there == need.thing && need.met_by(one))
            {
                continue;
            }
            let picks = self.list.picks(&need.thing, self.bombers).ok()?;
            let mut picks = picks.into_iter();
            let one = picks.find(|one| need.met_by(one) && (self.good)(&need.thing, one))?;
            self.add(&need.thing, one, above, all)?;
        }
        above.pop();
        all.push((thing, version));
        Some(())
    }
}

impl Need {
    pub fn met_by(&self, version: &Version) -> bool {
        !newer(&self.version, &version.version)
    }
}

/// Whether the first is newer than the second.
pub fn newer(version: &str, than: &str) -> bool {
    let parts = |version: &str| -> Vec<u32> {
        let mut parts: Vec<_> = version
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect();
        parts.resize(4, 0);
        parts
    };
    parts(version) > parts(than)
}

/// Things and versions become folders on a Windows PC.
pub fn good_thing(thing: &str) -> bool {
    let good = |part: &str| {
        part.len() <= 40
            && part.starts_with(|first: char| first.is_ascii_lowercase())
            && part
                .chars()
                .all(|one| one.is_ascii_lowercase() || one.is_ascii_digit() || one == '-')
            && !windows_keeps(part)
    };
    thing.len() <= 100 && thing.split('/').all(good)
}

/// Like 6.0.0, so that it's clear which of two is newer.
pub fn good_version(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    let good = |part: &&str| {
        let whole = part.chars().all(|one| one.is_ascii_digit());
        whole && (1..=9).contains(&part.len()) && (part.len() == 1 || !part.starts_with('0'))
    };
    parts.len() <= 4 && parts.iter().all(good)
}

/// The name of a file in the library, and nothing else that could be in an address.
pub fn good_file(file: &str) -> bool {
    file.len() == 64 && file.chars().all(|one| matches!(one, '0'..='9' | 'a'..='f'))
}

fn windows_keeps(name: &str) -> bool {
    let numbered = |start| {
        name.strip_prefix(start)
            .is_some_and(|rest: &str| rest.len() == 1 && rest != "0")
    };
    matches!(name, "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::signature::ParsedPublicKey;

    use super::*;

    /// Pasted by hand, and only missed on the day the spare is needed.
    #[test]
    fn both_keys_are_whole() {
        let LibraryKeys { key, spare } = LibraryKeys::built_in();
        assert_ne!(Some(&key), spare.as_ref());
        for key in [Some(key), spare].into_iter().flatten() {
            let key = BASE64_URL_SAFE_NO_PAD.decode(key).unwrap();
            assert!(ParsedPublicKey::new(&ED25519, key).is_ok());
        }
    }

    fn version(version: &str, bombers: u32, needs: &[(&str, &str)]) -> Version {
        let need = |(thing, version): &(&str, &str)| Need {
            thing: thing.to_string(),
            version: version.to_string(),
        };
        Version {
            version: version.to_string(),
            file: format!("{version} {bombers}"),
            size: 1,
            room: 1,
            bombers,
            needs: needs.iter().map(need).collect(),
            source: None,
            back: false,
            gone: false,
            inside: String::new(),
        }
    }

    fn list() -> List {
        let fuse = ["6.0.0", "6.9.0", "6.10.0"].map(|one| version(one, 20, &[]));
        let desk = [version("1.0.0", 20, &[("fuse", "6.0.0")])];
        let needs = [("fuse", "6.9.0"), ("desk", "1.0.0")];
        let chess = [version("2.0.0", 20, &needs), version("3.0.0", 22, &[])];
        List {
            number: 1,
            things: BTreeMap::from([
                ("fuse".to_string(), fuse.to_vec()),
                ("desk".to_string(), desk.to_vec()),
                ("game/chess".to_string(), chess.to_vec()),
            ]),
        }
    }

    #[test]
    fn the_newest_that_works_is_picked() {
        let mut list = list();
        let picked = |list: &List, thing: &str, bombers| {
            let picked = list.picks(thing, bombers);
            picked.map(|picks| picks[0].version.clone())
        };

        assert_eq!(picked(&list, "game/chess", 21).unwrap(), "2.0.0");
        assert_eq!(picked(&list, "game/chess", 22).unwrap(), "3.0.0");
        let old = picked(&list, "game/chess", 19);
        assert_eq!(old, Err(Missing::NewerBombers));
        assert_eq!(picked(&list, "game/go", 22), Err(Missing::NotThere));

        list.things.get_mut("fuse").unwrap()[2].back = true;
        assert_eq!(picked(&list, "fuse", 22).unwrap(), "6.9.0");
    }

    #[test]
    fn what_it_needs_comes_first_and_once() {
        let mut list = list();
        let needs = |list: &List, good: &dyn Fn(&str, &Version) -> bool| {
            let chess = list.find("game/chess", "2.0.0").unwrap();
            let all = list.with_needs("game/chess", chess, 21, good)?;
            let all = all
                .iter()
                .map(|(thing, one)| format!("{thing} {}", one.version));
            Some(all.collect::<Vec<_>>())
        };

        let newest = ["fuse 6.10.0", "desk 1.0.0", "game/chess 2.0.0"];
        assert_eq!(needs(&list, &|_, _| true).unwrap(), newest);
        let here = needs(&list, &|_, one| one.version != "6.10.0").unwrap();
        assert_eq!(here[0], "fuse 6.9.0");
        assert_eq!(needs(&list, &|_, one| one.version == "6.0.0"), None);

        // Two that need each other never end up in here, and don't hang anyone.
        let desk = &mut list.things.get_mut("desk").unwrap()[0];
        *desk = version("1.0.0", 20, &[("game/chess", "2.0.0")]);
        assert_eq!(needs(&list, &|_, _| true), None);
    }

    #[test]
    fn newer_is_by_number() {
        assert!(newer("6.10.0", "6.9.0") && newer("1.0.1", "1.0"));
        assert!(!newer("6.0.0", "6.0.0") && !newer("1.0", "1.0.0"));
    }

    #[test]
    fn names_are_safe_as_folders() {
        for good in ["fuse", "game/chess", "weather/outlines", "game/4-in-a-row"] {
            let expected = !good.contains("/4");
            assert_eq!(good_thing(good), expected, "{good}");
        }
        for bad in [
            "", "Game", "game/", "/game", "../game", "game/con", "com1", "a b",
        ] {
            assert!(!good_thing(bad), "{bad}");
        }
        assert!(good_version("6.0.0") && good_version("2026.12.25.1"));
        for bad in ["", "v6", "6.0.", "..", "6/0", "6 0", "6.00", "1.2.3.4.5"] {
            assert!(!good_version(bad), "{bad}");
        }
        assert!(good_file(&"0f".repeat(32)));
        assert!(!good_file(&"0F".repeat(32)) && !good_file("list"));
    }
}
