//! Fetches from the library, for Bombers. It needs no `cup` that's on and nobody signed
//! in, tells Astral nothing about who asks, and trusts only what the seal says.

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::header::RANGE;
use reqwest::{Client, Response, StatusCode};
use serde::Serialize;
use sha2::{Digest, Sha256};
use shared::{
    LARGEST_LIST, LIBRARY, LibraryKeys, List, Missing, Need, Opened, Sealed, Version, good_thing,
};
use tokio::io::AsyncWriteExt;
use tokio::task::spawn_blocking;
use tokio::time::{sleep, timeout};

use crate::Home;
use crate::unpack::unpack;

// What is half there. A fetch that ended goes on from it.
const COMING: &str = ".coming";
pub const SEEN: &str = "library.json";
const CONNECT: Duration = Duration::from_secs(10);
const SILENT: Duration = Duration::from_secs(30);
// With a list from before, nobody waits long for a newer one.
const NEWER_LIST: Duration = Duration::from_secs(5);
const TRIES: u32 = 3;
const TELL_EVERY: Duration = Duration::from_millis(250);

/// One line of what `cup get` says.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "now", rename_all = "kebab-case")]
pub enum Told {
    Getting {
        thing: String,
        done: u64,
        /// All that comes, with what it needs.
        size: u64,
        /// The most it takes on disk while it comes.
        room: u64,
    },
    Here {
        thing: String,
        version: String,
        folder: PathBuf,
        size: u64,
        /// The versions to use it with, which came too.
        needs: Vec<Need>,
        /// Left out when it is.
        #[serde(skip_serializing_if = "Clone::clone")]
        checked: bool,
    },
    /// For `--check`.
    Newest {
        thing: String,
        version: String,
        /// What would have to come.
        size: u64,
        #[serde(skip_serializing_if = "Clone::clone")]
        checked: bool,
    },
    Not(Not),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Not {
    pub why: Reason,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    NoInternet,
    NotThere,
    NoRoom,
    NewerBombers,
    Broken,
}

pub struct Get {
    pub thing: String,
    pub into: PathBuf,
    pub bombers: u32,
    /// Only says what the newest is.
    pub check: bool,
}

/// Whose seal counts. Only one made for trying things takes others than those built in.
pub fn library_keys() -> LibraryKeys {
    let tried = |name| match cfg!(debug_assertions) {
        true => std::env::var(name).ok(),
        false => None,
    };
    match tried("CUP_LIBRARY_KEY") {
        Some(key) => LibraryKeys {
            key,
            spare: tried("CUP_LIBRARY_SPARE"),
        },
        None => LibraryKeys::built_in(),
    }
}

type Tell<'a> = &'a (dyn Fn(Told) + Sync);

/// Says each line as it happens. False when it didn't work, and then the last line was
/// `Told::Not`.
pub async fn get(home: &Home, keys: &LibraryKeys, asked: &Get, tell: Tell<'_>) -> bool {
    match fetch(home, keys, asked, tell).await {
        Ok(()) => true,
        Err(not) => {
            tell(Told::Not(not));
            false
        }
    }
}

async fn fetch(home: &Home, keys: &LibraryKeys, asked: &Get, tell: Tell<'_>) -> Result<(), Not> {
    let thing = &asked.thing;
    let not_there = || no(Reason::NotThere, "That isn't on Bombers' server right now.");
    if !good_thing(thing) {
        return Err(not_there());
    }
    let into = std::path::absolute(&asked.into)?;
    let http = Client::builder()
        .connect_timeout(CONNECT)
        .read_timeout(SILENT)
        .build()?;
    let library = Library { home, http, into };

    let (list, old) = library.list_for(asked, keys).await?;
    let picks = list.picks(thing, asked.bombers).map_err(|why| match why {
        Missing::NotThere => not_there(),
        Missing::NewerBombers => no(Reason::NewerBombers, "This needs a newer Bombers."),
    })?;
    let gone = || {
        no(
            Reason::Broken,
            "Something this needs isn't on Bombers' server any more.",
        )
    };
    let newest = list.with_needs(thing, picks[0], asked.bombers, &|_, _| true);
    let mut all_of_it = newest.ok_or_else(gone)?;
    // Without a list that's surely the newest, what's here is good enough.
    if old.is_some()
        && let Some(these) = library.here(&list, asked)
    {
        all_of_it = these;
    }
    let to_come = library.missing(&all_of_it);
    let checked = old.is_none();
    if asked.check {
        let (_, newest) = all_of_it[all_of_it.len() - 1];
        tell(Told::Newest {
            thing: thing.clone(),
            version: newest.version.clone(),
            size: to_come.iter().map(|(_, one)| one.size).sum(),
            checked,
        });
        return Ok(());
    }
    if let (Some(why), false) = (old, to_come.is_empty()) {
        return Err(why);
    }

    if !to_come.is_empty() {
        fs::create_dir_all(library.into.join(COMING))?;
        let mut progress = Progress::new(thing, &to_come, tell);
        for (_, one) in &to_come {
            progress.done += library.had(one);
        }
        progress.say();
        for (thing, one) in &to_come {
            library.bring(thing, one, &mut progress).await?;
        }
        progress.done = progress.size;
        progress.say();
    }
    for (thing, one) in &all_of_it {
        let used = |need: &Need| {
            let used = all_of_it.iter().find(|(thing, _)| *thing == need.thing);
            used.map_or(need.clone(), |(thing, one)| Need {
                thing: thing.to_string(),
                version: one.version.clone(),
            })
        };
        tell(Told::Here {
            thing: thing.to_string(),
            version: one.version.clone(),
            folder: library.folder(thing, one),
            size: one.room,
            needs: one.needs.iter().map(used).collect(),
            checked,
        });
    }
    Ok(())
}

type Things<'a> = Vec<(&'a str, &'a Version)>;

struct Library<'a> {
    home: &'a Home,
    http: Client,
    into: PathBuf,
}

impl Library<'_> {
    /// Tries again when it can't be reached and what was asked for isn't here either.
    async fn list_for(&self, asked: &Get, keys: &LibraryKeys) -> Result<(List, Option<Not>), Not> {
        let mut tries = 1;
        loop {
            let got = self.list(keys).await;
            let why = match &got {
                Ok((list, Some(why))) if !asked.check && self.here(list, asked).is_none() => {
                    Some(why.why)
                }
                Ok(_) => None,
                Err(why) => Some(why.why),
            };
            if why != Some(Reason::NoInternet) || tries == TRIES {
                return got;
            }
            tries += 1;
            sleep(Duration::from_secs(1)).await;
        }
    }

    /// The newest that is here whole, with all it needs.
    fn here<'a>(&self, list: &'a List, asked: &'a Get) -> Option<Things<'a>> {
        let Get { thing, bombers, .. } = asked;
        let has = |thing: &str, one: &Version| self.has(thing, one);
        let picks = list.picks(thing, *bombers).ok()?;
        let mut there = picks.into_iter().filter(|one| self.has(thing, one));
        there.find_map(|one| list.with_needs(thing, one, *bombers, &has))
    }

    /// With why it isn't surely the newest, when that's so.
    async fn list(&self, keys: &LibraryKeys) -> Result<(List, Option<Not>), Not> {
        let seen = self.home.folder.join(SEEN);
        let last = fs::read_to_string(&seen).ok();
        let last = last.and_then(|text| open(&text, keys));
        let fetched = match last {
            Some(_) => timeout(NEWER_LIST, self.fetch_list()).await,
            None => Ok(self.fetch_list().await),
        };
        let fetched = match fetched.unwrap_or_else(|_| Err(unreachable())) {
            Ok(text) => match open(&text, keys) {
                Some(opened) => Ok((text, opened)),
                None => Err(no(
                    Reason::Broken,
                    "What Bombers' server sent isn't what it should be, so nothing was changed.",
                )),
            },
            Err(why) => Err(why),
        };
        match (fetched, last) {
            // An older list than the last one is somebody's trick, or a bucket put back.
            (Ok((_, opened)), Some(last)) if opened.older_than(&last) => {
                let why = no(
                    Reason::Broken,
                    "Bombers' server sent something older than before, so nothing was changed.",
                );
                Ok((last.list, Some(why)))
            }
            (Ok((text, opened)), _) => {
                replace(&seen, &text)?;
                Ok((opened.list, None))
            }
            (Err(why), Some(last)) => Ok((last.list, Some(why))),
            (Err(why), None) => Err(why),
        }
    }

    async fn fetch_list(&self) -> Result<String, Not> {
        let mut answer = self.ask(LIBRARY, 0).await?;
        if answer.status() == StatusCode::NOT_FOUND {
            return Err(no(
                Reason::NotThere,
                "That isn't on Bombers' server right now.",
            ));
        }
        if !answer.status().is_success() {
            return Err(unreachable());
        }
        let mut bytes = Vec::new();
        while let Some(more) = answer.chunk().await? {
            bytes.extend_from_slice(&more);
            if bytes.len() > LARGEST_LIST {
                return Err(broken());
            }
        }
        String::from_utf8(bytes).map_err(|_| broken())
    }

    async fn ask(&self, path: &str, from: u64) -> Result<Response, Not> {
        let page = self.home.astral.join(path).map_err(|_| unreachable())?;
        let mut asked = self.http.get(page);
        if from > 0 {
            asked = asked.header(RANGE, format!("bytes={from}-"));
        }
        Ok(asked.send().await?)
    }

    fn folder(&self, thing: &str, one: &Version) -> PathBuf {
        let mut folder = self.into.clone();
        folder.extend(thing.split('/'));
        folder.join(&one.version)
    }

    /// Its folder only ever appears when it's whole.
    fn has(&self, thing: &str, one: &Version) -> bool {
        self.folder(thing, one).is_dir()
    }

    fn missing<'a>(&self, all: &Things<'a>) -> Things<'a> {
        let missing = all.iter().filter(|(thing, one)| !self.has(thing, one));
        missing.copied().collect()
    }

    fn part(&self, one: &Version, ends: &str) -> PathBuf {
        let name = format!("{}.{ends}", one.file);
        self.into.join(COMING).join(name)
    }

    fn had(&self, one: &Version) -> u64 {
        let part = fs::metadata(self.part(one, "part"));
        part.map_or(0, |part| part.len()).min(one.size)
    }

    async fn bring(
        &self,
        thing: &str,
        one: &Version,
        progress: &mut Progress<'_>,
    ) -> Result<(), Not> {
        let lock_file = self.part(one, "lock");
        let lock = File::create(&lock_file)?;
        // Another `cup` may be fetching the same one.
        let _lock = spawn_blocking(move || lock.lock().map(|()| lock))
            .await
            .map_err(|_| broken())??;
        let before = progress.done.saturating_sub(self.had(one));
        if !self.has(thing, one) {
            let part = self.part(one, "part");
            for again in [true, false] {
                self.download(one, &part, before, progress).await?;
                if hash(part.clone()).await? == one.file {
                    break;
                }
                fs::remove_file(&part)?;
                if !again {
                    return Err(broken());
                }
            }
            let (fresh, target) = (self.part(one, "new"), self.folder(thing, one));
            let (room, zip) = (one.room, part.clone());
            spawn_blocking(move || unpack(&zip, &fresh, &target, room))
                .await
                .map_err(|_| broken())??;
            fs::remove_file(&part)?;
        }
        progress.done = before + one.size;
        progress.say();
        // Whoever waits for it finds the folder there.
        let _ = fs::remove_file(lock_file);
        Ok(())
    }

    /// Goes on from what's there, also when the line breaks on the way.
    async fn download(
        &self,
        one: &Version,
        part: &Path,
        before: u64,
        progress: &mut Progress<'_>,
    ) -> Result<(), Not> {
        let mut failed = 0;
        loop {
            let had = fs::metadata(part).map_or(0, |part| part.len());
            if had == one.size {
                return Ok(());
            }
            if had > one.size {
                fs::remove_file(part)?;
                continue;
            }
            let went = self.go_on(one, part, had, before, progress).await;
            let has = fs::metadata(part).map_or(0, |part| part.len());
            failed = if has > had { 0 } else { failed + 1 };
            match went {
                Err(why) if why.why != Reason::NoInternet || failed == TRIES => return Err(why),
                Ok(()) if failed == TRIES => return Err(broken()),
                Err(_) => sleep(Duration::from_secs(1)).await,
                Ok(()) => {}
            }
        }
    }

    async fn go_on(
        &self,
        one: &Version,
        part: &Path,
        had: u64,
        before: u64,
        progress: &mut Progress<'_>,
    ) -> Result<(), Not> {
        let mut answer = self.ask(&format!("{LIBRARY}/{}", one.file), had).await?;
        let mut had = match answer.status() {
            StatusCode::PARTIAL_CONTENT => had,
            StatusCode::OK => 0,
            StatusCode::NOT_FOUND => return Err(broken()),
            _ => return Err(unreachable()),
        };
        let mut open = tokio::fs::OpenOptions::new();
        open.create(true).write(true);
        match had {
            0 => open.truncate(true),
            _ => open.append(true),
        };
        let mut into = open.open(part).await?;
        let went = loop {
            let more = match answer.chunk().await {
                Ok(Some(more)) => more,
                Ok(None) => break Ok(()),
                Err(error) => break Err(error.into()),
            };
            had += more.len() as u64;
            if had > one.size {
                break Err(broken());
            }
            into.write_all(&more).await?;
            progress.done = before + had;
            progress.say_sometimes();
        };
        into.flush().await?;
        went
    }
}

struct Progress<'a> {
    thing: String,
    done: u64,
    size: u64,
    room: u64,
    said: Instant,
    tell: Tell<'a>,
}

impl<'a> Progress<'a> {
    fn new(thing: &str, to_come: &Things, tell: Tell<'a>) -> Self {
        Self {
            thing: thing.to_string(),
            done: 0,
            size: to_come.iter().map(|(_, one)| one.size).sum(),
            room: to_come.iter().map(|(_, one)| one.size + one.room).sum(),
            said: Instant::now(),
            tell,
        }
    }

    fn say(&mut self) {
        self.said = Instant::now();
        (self.tell)(Told::Getting {
            thing: self.thing.clone(),
            done: self.done.min(self.size),
            size: self.size,
            room: self.room,
        });
    }

    fn say_sometimes(&mut self) {
        if self.said.elapsed() >= TELL_EVERY {
            self.say();
        }
    }
}

pub fn open(text: &str, keys: &LibraryKeys) -> Option<Opened> {
    let sealed: Sealed = serde_json::from_str(text).ok()?;
    sealed.open_with(keys)
}

/// Whole or not at all, also when two `cup get` do it at once.
fn replace(file: &Path, text: &str) -> std::io::Result<()> {
    let fresh = file.with_extension(format!("{}.new", std::process::id()));
    fs::write(&fresh, text)?;
    fs::rename(fresh, file)
}

async fn hash(part: PathBuf) -> Result<String, Not> {
    let hash = spawn_blocking(move || hash_of(&part));
    Ok(hash.await.map_err(|_| broken())??)
}

pub fn hash_of(file: &Path) -> std::io::Result<String> {
    let mut file = File::open(file)?;
    let mut hash = Sha256::new();
    let mut some = vec![0; 64 * 1024];
    loop {
        match file.read(&mut some)? {
            0 => break,
            size => hash.update(&some[..size]),
        }
    }
    let hash = hash.finalize();
    Ok(hash.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn no(why: Reason, text: impl Into<String>) -> Not {
    let text = text.into();
    Not { why, text }
}

fn unreachable() -> Not {
    no(
        Reason::NoInternet,
        "Bombers' server can't be reached right now.",
    )
}

fn broken() -> Not {
    no(
        Reason::Broken,
        "What came isn't what it should be, so nothing was changed.",
    )
}

impl From<reqwest::Error> for Not {
    fn from(_: reqwest::Error) -> Self {
        unreachable()
    }
}

impl From<std::io::Error> for Not {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
                no(Reason::NoRoom, "There isn't enough room on this computer.")
            }
            _ => no(Reason::Broken, format!("It couldn't be saved: {error}.")),
        }
    }
}
