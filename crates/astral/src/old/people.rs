//! Accounts and who is friends with whom. An account nobody has signed in to yet looks
//! like the old one. After that only what happens between two people is followed.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use shared::{BANNER, BIRTHDAY, PICTURE, TIMEZONE, Thing, friend_code};
use ulid::Ulid;

use super::{Came, MAY_LEAVE, OldPair, OldPerson, OldPicture, State, Went};
use crate::friends::{are_friends, asks, befriend, blocks, part, take_back};
use crate::profile::fill;
use crate::store::{Store, now as now_is};

/// What was said last of two people, with their old ids.
#[derive(Clone, PartialEq)]
struct Said {
    state: State,
    by: String,
}

/// What a run made of that.
struct Then {
    said: Said,
    /// Whether a block came with it.
    made: bool,
    seen: i64,
}

impl Store {
    pub(super) async fn old_people(
        &self,
        people: Arc<Vec<OldPerson>>,
        pairs: Vec<OldPair>,
    ) -> Result<Went> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            nobody_vanished(&turn, &people, &pairs)?;
            let mut went = Went::default();
            for person in people.iter() {
                account(&turn, person, &mut went)?;
            }
            leave(&turn, &people, &mut went)?;
            between(&turn, pairs, &mut went)?;
            turn.commit()?;
            Ok(went)
        })
        .await
    }
}

/// A server that lost something must never look as if people had left.
fn nobody_vanished(turn: &Transaction, people: &[OldPerson], pairs: &[OldPair]) -> Result<()> {
    let here: HashSet<&str> = people.iter().map(|person| person.id.as_str()).collect();
    let friends = pairs.iter().filter(|pair| pair.state == State::Accepted);
    let friends: HashSet<_> = friends.map(|pair| (&*pair.one, &*pair.other)).collect();

    let (mut known, mut missing) = (0, 0);
    for id in ids(turn)? {
        known += 1;
        missing += i64::from(!here.contains(id.as_str()));
    }
    few(missing, known, "accounts")?;

    (known, missing) = (0, 0);
    let mut rows = turn.prepare("SELECT one, other FROM old_pairs WHERE state = 'accepted'")?;
    let mut rows = rows.query([])?;
    while let Some(row) = rows.next()? {
        let (one, other): (String, String) = (row.get(0)?, row.get(1)?);
        known += 1;
        missing += i64::from(!friends.contains(&(&*one, &*other)));
    }
    few(missing, known, "friendships")
}

fn few(missing: i64, known: i64, what: &str) -> Result<()> {
    ensure!(
        missing <= MAY_LEAVE.max(known / 10),
        "{missing} of {known} {what} are missing on the old server"
    );
    Ok(())
}

fn ids(turn: &Transaction) -> Result<Vec<String>> {
    let mut rows = turn.prepare("SELECT id FROM old_people")?;
    let ids = rows.query_map([], |row| row.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// Whose account an old id is now.
pub(super) fn person(turn: &Transaction, old: &str) -> Result<Option<String>> {
    let person = "SELECT person FROM old_people WHERE id = ?1";
    let mut person = turn.prepare_cached(person)?;
    Ok(person.query_row([old], |row| row.get(0)).optional()?)
}

fn waits(turn: &Transaction, person: &str) -> Result<bool> {
    let waits = "SELECT waits FROM people WHERE id = ?1";
    Ok(turn.query_row(waits, [person], |row| row.get(0))?)
}

fn account(turn: &Transaction, old: &OldPerson, went: &mut Went) -> Result<()> {
    if let Some(person) = person(turn, &old.id)? {
        if waits(turn, &person)? {
            follow(turn, &person, old, went)?;
        }
        return Ok(());
    }
    let here = "SELECT id FROM people WHERE discord = ?1";
    let here = turn.query_row(here, [&old.discord], |row| row.get::<_, String>(0));
    let person = match here.optional()? {
        Some(person) => {
            went.numbers.known_people += 1;
            // The one that friends know them by, unless somebody has it here.
            turn.execute(
                "UPDATE OR IGNORE people SET code = ?2 WHERE id = ?1",
                params![person, code(old)?],
            )?;
            for (what, text) in rows(old) {
                if let Some(text) = text
                    && !has(turn, &person, what)?
                {
                    fill(turn, &person, what, &text, None, false)?;
                }
            }
            person
        }
        None => {
            went.numbers.new_people += 1;
            went.numbers.without_discord += u64::from(old.discord.is_none());
            went.numbers.banned += u64::from(old.banned);
            let person = Ulid::generate().to_string();
            turn.execute(
                "INSERT INTO people (id, discord, name, joined, code, waits)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1)",
                params![person, old.discord, old.name, old.joined, code(old)?],
            )?;
            person
        }
    };
    // What somebody has here already is never replaced by an old one, nor once it's gone.
    let kept = |what: &str, picture: &Option<OldPicture>| -> Result<_> {
        let version = picture.as_ref().map(OldPicture::version);
        Ok(has(turn, &person, what)?.then(|| version.unwrap_or_default()))
    };
    let (picture, banner) = (kept(PICTURE, &old.picture)?, kept(BANNER, &old.banner)?);
    turn.execute(
        "INSERT INTO old_people (id, person, picture, banner) VALUES (?1, ?2, ?3, ?4)",
        params![old.id, person, picture, banner],
    )?;
    if waits(turn, &person)? {
        follow(turn, &person, old, went)?;
    }
    Ok(())
}

fn code(old: &OldPerson) -> Result<String> {
    friend_code(&old.code).context("an old friend code isn't one")
}

/// Makes an account that waits look like the old one.
fn follow(turn: &Transaction, person: &str, old: &OldPerson, went: &mut Went) -> Result<()> {
    let name = "UPDATE people SET name = ?2 WHERE id = ?1 AND name <> ?2";
    let mut changed = turn.execute(name, [person, &old.name])?;
    turn.execute(
        "UPDATE OR IGNORE people SET code = ?2, discord = ?3 WHERE id = ?1",
        params![person, code(old)?, old.discord],
    )?;
    for (what, text) in rows(old) {
        match text {
            Some(text) => fill(turn, person, what, &text, None, false)?,
            None => {
                let clear = "DELETE FROM profile WHERE person = ?1 AND what = ?2";
                turn.execute(clear, [person, what])?;
            }
        }
    }
    // Whether friends see the picture and the banner, which are all they see so far.
    changed += turn.execute(
        "UPDATE profile SET everyone = ?2
         WHERE person = ?1 AND what IN ('picture', 'banner') AND everyone <> ?2",
        params![person, !old.hidden],
    )?;
    if changed > 0 {
        let person = person.to_string();
        went.came.push(Came::Person { person });
    }
    Ok(())
}

/// Nobody sees these until their owner says so.
fn rows(old: &OldPerson) -> [(&'static str, Option<String>); 2] {
    let good = |what: &str, text: &Option<String>| {
        let thing = Thing::called(what)?;
        thing.good(text.as_deref()?).ok()
    };
    [
        (BIRTHDAY, good(BIRTHDAY, &old.birthday)),
        (TIMEZONE, good(TIMEZONE, &old.timezone)),
    ]
}

fn has(turn: &Transaction, person: &str, what: &str) -> Result<bool> {
    let has = "SELECT 1 FROM profile WHERE person = ?1 AND what = ?2";
    Ok(turn.prepare_cached(has)?.exists([person, what])?)
}

/// An account that was deleted there goes here too, unless somebody has signed in to it.
fn leave(turn: &Transaction, people: &[OldPerson], went: &mut Went) -> Result<()> {
    let here: HashSet<&str> = people.iter().map(|person| person.id.as_str()).collect();
    for id in ids(turn)? {
        if here.contains(id.as_str()) {
            continue;
        }
        let person = person(turn, &id)?.context("an old account is gone")?;
        for pair in ["one", "other"] {
            turn.execute(&format!("DELETE FROM old_pairs WHERE {pair} = ?1"), [&id])?;
        }
        if !waits(turn, &person)? {
            turn.execute("DELETE FROM old_people WHERE id = ?1", [&id])?;
            continue;
        }
        for friend in erase(turn, &person)? {
            went.came.push(Came::Pair {
                one: person.clone(),
                other: friend,
            });
        }
        // Its files leave the bucket first. The next run does the rest.
        let files = "SELECT 1 FROM files WHERE person = ?1";
        if !turn.prepare(files)?.exists([&person])? {
            turn.execute("DELETE FROM old_people WHERE id = ?1", [&id])?;
            turn.execute("DELETE FROM people WHERE id = ?1", [&person])?;
            went.numbers.left += 1;
        }
    }
    Ok(())
}

/// Everything of an account but itself. Gives back whoever knew it.
fn erase(turn: &Transaction, person: &str) -> Result<Vec<String>> {
    let known = "SELECT friend FROM friends WHERE person = ?1
         UNION SELECT asked FROM requests WHERE asker = ?1
         UNION SELECT asker FROM requests WHERE asked = ?1
         UNION SELECT theirs.person FROM in_chat AS mine JOIN in_chat AS theirs USING (chat)
             WHERE mine.person = ?1 AND theirs.person <> ?1";
    let mut known = turn.prepare(known)?;
    let known = known.query_map([person], |row| row.get(0))?;
    let known = known.collect::<rusqlite::Result<Vec<String>>>()?;

    let chats = "SELECT chat FROM in_chat WHERE person = ?1";
    let mut chats = turn.prepare(chats)?;
    let chats = chats.query_map([person], |row| row.get(0))?;
    for chat in chats.collect::<rusqlite::Result<Vec<i64>>>()? {
        for table in ["message_files", "old_messages", "messages", "in_chat"] {
            turn.execute(&format!("DELETE FROM {table} WHERE chat = ?1"), [chat])?;
        }
        turn.execute("DELETE FROM chats WHERE id = ?1", [chat])?;
    }
    for (table, column) in [
        ("friends", "person"),
        ("friends", "friend"),
        ("requests", "asker"),
        ("requests", "asked"),
        ("blocks", "person"),
        ("blocks", "blocked"),
        ("members", "friend"),
        ("invites", "person"),
        ("rings", "asked"),
        ("profile", "person"),
    ] {
        let gone = format!("DELETE FROM {table} WHERE {column} = ?1");
        turn.execute(&gone, [person])?;
    }
    Ok(known)
}

fn between(turn: &Transaction, pairs: Vec<OldPair>, went: &mut Went) -> Result<()> {
    let mut before: HashMap<(String, String), Then> = HashMap::new();
    let mut rows = turn.prepare("SELECT one, other, state, by, made, seen FROM old_pairs")?;
    let mut rows = rows.query([])?;
    while let Some(row) = rows.next()? {
        let state = state(&row.get::<_, String>(2)?)?;
        let said = Said {
            state,
            by: row.get(3)?,
        };
        let (made, seen) = (row.get(4)?, row.get(5)?);
        let then = Then { said, made, seen };
        before.insert((row.get(0)?, row.get(1)?), then);
    }
    // In the same order every time.
    let mut all: BTreeMap<_, _> = before.keys().map(|pair| (pair.clone(), None)).collect();
    all.extend(pairs.into_iter().map(|pair| {
        let said = Said {
            state: pair.state,
            by: pair.by,
        };
        ((pair.one, pair.other), Some((said, pair.since)))
    }));

    for ((one, other), now) in all {
        let before = before.get(&(one.clone(), other.clone()));
        let same = before.map(|then| &then.said) == now.as_ref().map(|(said, _)| said);
        let (Some(me), Some(them)) = (person(turn, &one)?, person(turn, &other)?) else {
            continue;
        };
        if same {
            continue;
        }
        let two = |said: &Said| match said.by == one {
            true => (me.clone(), them.clone()),
            false => (them.clone(), me.clone()),
        };
        let mut changed = false;
        if let Some(then) = before {
            changed |= over(turn, then, two(&then.said), now.as_ref())?;
            went.numbers.undone += u64::from(now.is_none());
        }
        let mut made = false;
        if let Some((said, since)) = &now {
            let new = begins(turn, said.state, two(said), *since)?;
            made = new && said.state == State::Blocked;
            changed |= new;
            *match said.state {
                State::Accepted => &mut went.numbers.friends,
                State::Pending => &mut went.numbers.requests,
                State::Blocked => &mut went.numbers.blocks,
            } += u64::from(new);
        }
        match now {
            Some((said, _)) => turn.execute(
                "INSERT OR REPLACE INTO old_pairs (one, other, state, by, made, seen)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![one, other, word(said.state), said.by, made, now_is()?],
            )?,
            None => turn.execute(
                "DELETE FROM old_pairs WHERE one = ?1 AND other = ?2",
                [&one, &other],
            )?,
        };
        if changed {
            went.came.push(Came::Pair {
                one: me,
                other: them,
            });
        }
    }
    Ok(())
}

/// What was so between them isn't any more. `by` asked or blocked.
fn over(
    turn: &Transaction,
    then: &Then,
    (by, to): (String, String),
    now: Option<&(Said, i64)>,
) -> Result<bool> {
    let state = then.said.state;
    let since = match state {
        State::Accepted => "SELECT since FROM friends WHERE person = ?1 AND friend = ?2",
        State::Pending => "SELECT since FROM requests WHERE asker = ?1 AND asked = ?2",
        State::Blocked => "SELECT since FROM blocks WHERE person = ?1 AND blocked = ?2",
    };
    let since = turn.query_row(since, [&by, &to], |row| row.get::<_, i64>(0));
    if since.optional()?.is_none_or(|since| since > then.seen) {
        return Ok(false);
    }
    let still = now.is_some_and(|(now, _)| now.state == state);
    match state {
        State::Accepted if !still => part(turn, &by, &to),
        State::Pending => take_back(turn, &by, &to),
        State::Blocked if then.made => {
            let unblock = "DELETE FROM blocks WHERE person = ?1 AND blocked = ?2";
            Ok(turn.execute(unblock, [&by, &to])? > 0)
        }
        _ => Ok(false),
    }
}

/// Says whether that is new here.
fn begins(
    turn: &Transaction,
    state: State,
    (by, to): (String, String),
    since: i64,
) -> Result<bool> {
    let friends = are_friends(turn, &by, &to)?;
    match state {
        State::Blocked => {
            part(turn, &by, &to)?;
            take_back(turn, &by, &to)?;
            take_back(turn, &to, &by)?;
            let block = "INSERT OR IGNORE INTO blocks (person, blocked, since)
                 VALUES (?1, ?2, ?3)";
            Ok(turn.execute(block, params![by, to, since])? > 0)
        }
        _ if friends || blocks(turn, &by, &to)? => Ok(false),
        State::Accepted if blocks(turn, &to, &by)? => Ok(false),
        State::Accepted => {
            befriend(turn, &by, &to, since)?;
            Ok(true)
        }
        // The other one asked here, so both want it.
        State::Pending if asks(turn, &to, &by)? => {
            befriend(turn, &by, &to, since)?;
            Ok(true)
        }
        State::Pending => {
            let ask = "INSERT OR IGNORE INTO requests (asker, asked, since) VALUES (?1, ?2, ?3)";
            Ok(turn.execute(ask, params![by, to, since])? > 0)
        }
    }
}

fn word(state: State) -> &'static str {
    match state {
        State::Pending => "pending",
        State::Accepted => "accepted",
        State::Blocked => "blocked",
    }
}

fn state(word: &str) -> Result<State> {
    [State::Pending, State::Accepted, State::Blocked]
        .into_iter()
        .find(|state| self::word(*state) == word)
        .context("two people are something unknown")
}
