//! The one way to read what people wrote: on the VPS, as root, for when a law asks.
//! Every use is written down before anything is handed over.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs::write as put;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use bucket::Bucket;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use rusqlite::{Connection, OptionalExtension, params};
use shared::{Called, friend_code};

use crate::chats::{COLUMNS, Kept};
use crate::message_files::{Along, open};
use crate::seal::Seal;
use crate::store::{Store, now, whole};

/// Whose messages, and why, if that's said.
#[derive(Debug, Default, PartialEq)]
pub struct Wanted {
    code: String,
    why: Option<String>,
    /// Only with this person.
    with: Option<String>,
    from: Option<Date>,
    /// This day is the last.
    to: Option<Date>,
}

const HOW: &str = "Type it like this:
  astral-messages <friend code>
To take less: --with <friend code>  --from 2027-01-31  --to 2027-02-28
To write down a reason: --why \"the reason\"";

impl Wanted {
    pub fn read(typed: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut wanted = Self::default();
        let mut typed = typed.into_iter();
        while let Some(word) = typed.next() {
            let mut next = || typed.next().context(HOW);
            match word.as_str() {
                "--why" => wanted.why = Some(next()?.trim().to_string()),
                "--with" => wanted.with = Some(code(&next()?)?),
                "--from" => wanted.from = Some(day(&next()?)?),
                "--to" => wanted.to = Some(day(&next()?)?),
                _ if wanted.code.is_empty() && !word.starts_with('-') => {
                    wanted.code = code(&word)?;
                }
                _ => bail!(HOW),
            }
        }
        if wanted.code.is_empty() {
            bail!(HOW);
        }
        Ok(wanted)
    }

    fn since(&self) -> Result<i64> {
        self.from.map_or(Ok(0), start)
    }

    fn until(&self) -> Result<i64> {
        match self.to {
            Some(day) => start(day.checked_add(1.day())?),
            None => Ok(i64::MAX),
        }
    }
}

fn code(typed: &str) -> Result<String> {
    friend_code(typed).with_context(|| format!("{typed} isn't a friend code."))
}

fn day(typed: &str) -> Result<Date> {
    let day = typed.parse().ok();
    day.with_context(|| format!("{typed} isn't a day. One looks like 2027-01-31."))
}

fn start(day: Date) -> Result<i64> {
    Ok(day
        .to_zoned_datetime(TimeZone::UTC)?
        .timestamp()
        .as_millisecond())
}

fn when(at: u64) -> Result<String> {
    let at = Timestamp::from_millisecond(at as i64)?;
    Ok(at.strftime("%Y-%m-%d %H:%M:%S").to_string())
}

/// What there is, before anybody decides.
#[derive(Debug, PartialEq)]
pub struct There {
    pub name: String,
    pub messages: u64,
}

const WHICH: &str = "FROM messages
    JOIN in_chat AS one ON one.chat = messages.chat AND one.person = ?1
    WHERE at >= ?3 AND at < ?4 AND sealed IS NOT NULL
    AND (?2 IS NULL OR EXISTS (
        SELECT 1 FROM in_chat AS other
        WHERE other.chat = messages.chat AND other.person = ?2 AND other.person <> ?1
    ))";

struct Whose {
    id: String,
    name: String,
    with: Option<String>,
}

fn whose(db: &Connection, wanted: &Wanted) -> Result<Whose> {
    let person = |code: &str| -> Result<(String, String)> {
        let person = "SELECT id, name FROM people WHERE code = ?1";
        let person = db.query_row(person, [code], |row| Ok((row.get(0)?, row.get(1)?)));
        let person = person.optional()?;
        person.with_context(|| format!("Nobody has the friend code {code}."))
    };
    let (id, name) = person(&wanted.code)?;
    let with = wanted.with.as_deref().map(person).transpose()?;
    let with = with.map(|(id, _)| id);
    Ok(Whose { id, name, with })
}

fn count(db: &Connection, whose: &Whose, wanted: &Wanted) -> Result<u64> {
    let count = format!("SELECT count(*) {WHICH}");
    let of = params![whose.id, whose.with, wanted.since()?, wanted.until()?];
    Ok(db.query_row(&count, of, |row| whole(row, 0))?)
}

/// What someone's messages say, and the pictures and files in them.
struct Taken {
    text: String,
    files: Vec<String>,
}

/// Puts them in a new folder, and says which pictures and files couldn't be had.
pub async fn hand_over(
    store: &Store,
    bucket: Option<&Bucket>,
    seal: &Arc<Seal>,
    wanted: &Arc<Wanted>,
    folder: &Path,
) -> Result<Vec<String>> {
    let made = new_folder(folder);
    made.with_context(|| format!("{} can't be made", folder.display()))?;
    let taken = store.take(seal, wanted).await?;
    put(folder.join("messages.txt"), taken.text)?;
    let mut missing = Vec::new();
    for file in taken.files {
        let name = file.rsplit('/').next().unwrap_or(&file);
        match fetch(bucket, seal, &file).await {
            Ok(there) => put(folder.join(name), there)?,
            Err(why) => missing.push(format!("{name}: {why:#}")),
        }
    }
    Ok(missing)
}

/// Only for whoever makes it.
#[cfg(unix)]
fn new_folder(folder: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(folder)
}

#[cfg(not(unix))]
fn new_folder(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir(folder)
}

async fn fetch(bucket: Option<&Bucket>, seal: &Seal, file: &str) -> Result<Vec<u8>> {
    let bucket = bucket.context("there is no bucket for pictures")?;
    let there = bucket.get(file).await?.context("it isn't in the bucket")?;
    open(seal, file, &there.bytes().await?)
}

impl Store {
    pub async fn wanted(&self, wanted: &Arc<Wanted>) -> Result<There> {
        let wanted = wanted.clone();
        self.with(move |db| {
            let whose = whose(db, &wanted)?;
            let messages = count(db, &whose, &wanted)?;
            let name = whose.name;
            Ok(There { name, messages })
        })
        .await
    }

    /// First it's written down that they were taken.
    async fn take(&self, seal: &Arc<Seal>, wanted: &Arc<Wanted>) -> Result<Taken> {
        let (seal, wanted) = (seal.clone(), wanted.clone());
        self.with(move |db| {
            let whose = whose(db, &wanted)?;
            let many = count(db, &whose, &wanted)?;
            let day = |day: Option<Date>| day.map(|day| day.to_string());
            db.execute(
                "INSERT INTO handed_over (at, person, with_person, since, until, why, messages)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    now()?,
                    whose.id,
                    whose.with,
                    day(wanted.from),
                    day(wanted.to),
                    wanted.why,
                    many as i64
                ],
            )?;
            write(db, &seal, &whose, &wanted)
        })
        .await
    }
}

fn write(db: &Connection, seal: &Seal, whose: &Whose, wanted: &Wanted) -> Result<Taken> {
    let all = format!("SELECT {COLUMNS} {WHICH} ORDER BY messages.chat, at");
    let mut all = db.prepare(&all)?;
    let of = params![whose.id, whose.with, wanted.since()?, wanted.until()?];
    let mut chats: BTreeMap<i64, Vec<Kept>> = BTreeMap::new();
    for kept in all.query_map(of, Kept::read)? {
        let kept = kept?;
        chats.entry(kept.chat).or_default().push(kept);
    }

    let mut files = Vec::new();
    let mut out = format!("Messages of {} ({})\n", whose.name, whose.id);
    if let Some(why) = &wanted.why {
        writeln!(out, "Why: {why}")?;
    }
    writeln!(out, "Times are UTC.")?;
    for (chat, messages) in chats {
        let mut people = db.prepare_cached(
            "SELECT id, name FROM people JOIN in_chat ON person = id
             WHERE chat = ?1 AND id <> ?2",
        )?;
        let other = people.query_row(params![chat, whose.id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        writeln!(out, "\nWith {} ({})", other.1, other.0)?;
        for kept in messages {
            let by = match kept.writer == whose.id {
                true => &whose.name,
                false => &other.1,
            };
            let edited = if kept.edited { " (edited)" } else { "" };
            let Some(said) = kept.said(seal)? else {
                continue;
            };
            // Further lines stand in, so nobody can write one that looks like another's.
            let words = said.words.replace('\n', "\n    ");
            let words = match kept.call {
                Some(call) => in_words(&call),
                None => words,
            };
            writeln!(out, "{}  {by}{edited}: {words}", when(kept.at)?)?;
            let Some(there) = Along::find(db, kept.chat, kept.at)? else {
                continue;
            };
            let version = &there.version;
            match said.file {
                Some(name) => writeln!(out, "    with the file {name}, here as {version}")?,
                None => writeln!(out, "    with the picture {version}")?,
            }
            files.push(there.file);
        }
    }
    let text = out;
    Ok(Taken { text, files })
}

fn in_words(call: &Called) -> String {
    let kind = if call.video { "video call" } else { "call" };
    match call.lasted {
        Some(lasted) => format!("[{kind}, {lasted} seconds]"),
        None => format!("[{kind}, nobody picked up]"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "1234-5678-9012-3456";

    fn read(typed: &[&str]) -> Result<Wanted> {
        Wanted::read(typed.iter().map(|word| word.to_string()))
    }

    #[test]
    fn it_needs_somebody() {
        let wanted = read(&["1234567890123456", "--why", "a judge"]).unwrap();
        assert_eq!(
            (wanted.code.as_str(), wanted.why.as_deref()),
            (CODE, Some("a judge"))
        );
        assert_eq!(wanted.until().unwrap(), i64::MAX);
        assert_eq!(read(&[CODE]).unwrap().why, None);

        for bad in [
            &[][..],
            &[CODE, "--why"],
            &["--why", "a judge"],
            &["Anju", "--why", "a judge"],
            &[CODE, CODE, "--why", "a judge"],
            &[CODE, "--why", "a judge", "--from", "yesterday"],
        ] {
            assert!(read(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_last_day_is_in_it() {
        let days = ["--from", "1970-01-02", "--to", "1970-01-02"];
        let wanted = read(&[&[CODE, "--why", "a judge"][..], &days].concat()).unwrap();
        let day = 24 * 60 * 60 * 1000;
        assert_eq!(
            (wanted.since().unwrap(), wanted.until().unwrap()),
            (day, 2 * day)
        );
        assert_eq!(when(day as u64).unwrap(), "1970-01-02 00:00:00");
    }
}
