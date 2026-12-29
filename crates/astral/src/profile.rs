use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter,
};
use shared::{
    Edit, Edited, Filled, Group, LOCATION, Mine, Other, Place, Said, Shown, TIMEZONE, Theirs,
    Thing, good_group,
};
use ulid::Ulid;

use crate::app::Astral;
use crate::friends::are_friends;
use crate::person::Someone;
use crate::problem::Problem;
use crate::store::Store;

const MOST_GROUPS: i64 = 50;

/// What each page looks like to one person, only to see that one is different: by id,
/// their friends' and their own.
pub(crate) type Pages = HashMap<String, u64>;

/// Whether ?2 may see a row of `profile`, once they're known to be friends.
pub(crate) const SHOWN: &str = "(everyone OR EXISTS (
    SELECT 1 FROM shown JOIN members ON members.in_group = shown.in_group
    WHERE shown.person = profile.person AND shown.what = profile.what
    AND members.friend = ?2))";

pub async fn mine<S: Someone>(
    State(astral): State<Arc<Astral>>,
    someone: S,
) -> Result<Json<Mine>, Problem> {
    Ok(Json(astral.store.mine(someone.person().id).await?))
}

/// Someone who isn't a friend and someone who isn't there get the same answer.
pub async fn theirs<S: Someone>(
    State(astral): State<Arc<Astral>>,
    someone: S,
    Path(friend): Path<String>,
) -> Result<Result<Json<Theirs>, StatusCode>, Problem> {
    let theirs = astral.store.theirs(someone.person().id, friend).await?;
    Ok(theirs.map(Json).ok_or(StatusCode::NOT_FOUND))
}

pub async fn edit<S: Someone>(
    State(astral): State<Arc<Astral>>,
    someone: S,
    Json(edit): Json<Edit>,
) -> Result<Json<Edited>, Problem> {
    // The list of places is a file of its own, so it's asked first.
    let place = match edit {
        Edit::Live { number } => astral.places.numbered(number).await?,
        _ => None,
    };
    let takes_off = matches!(
        edit,
        Edit::Clear { .. } | Edit::Fill { .. } | Edit::Dress { .. }
    );
    let me = someone.person().id;
    let went = astral.store.edit(me.clone(), edit, place).await?;
    if takes_off {
        astral.pictures.tidy_soon();
    }
    // Who sees their picture may be different now.
    if went == Edited::Done {
        astral.news.about(&me);
    }
    Ok(Json(went))
}

impl Store {
    async fn mine(&self, me: String) -> Result<Mine> {
        self.with(move |db| {
            let db = db.transaction()?;
            whole_page(&db, &me)
        })
        .await
    }

    pub(crate) async fn pages(&self, me: String) -> Result<Pages> {
        self.with(move |db| {
            let db = db.transaction()?;
            let mut pages = HashMap::new();
            let friends = "SELECT friend FROM friends WHERE person = ?1";
            for friend in names(&db, friends, [&me])? {
                pages.insert(friend, DefaultHasher::new());
            }
            let mut rows = db.prepare_cached(&format!(
                "SELECT what, text, place, profile.person FROM friends
                 JOIN profile ON profile.person = friends.friend
                 WHERE friends.person = ?1 AND {SHOWN} ORDER BY profile.person, what"
            ))?;
            let mut rows = rows.query([&me, &me])?;
            while let Some(row) = rows.next()? {
                let friend: String = row.get(3)?;
                let page = pages.entry(friend).or_default();
                serde_json::to_string(&said(row)?)?.hash(page);
            }
            let mut mine = DefaultHasher::new();
            serde_json::to_string(&whole_page(&db, &me)?)?.hash(&mut mine);
            pages.insert(me, mine);
            let pages = pages.into_iter().map(|(who, page)| (who, page.finish()));
            Ok(pages.collect())
        })
        .await
    }

    /// None when they aren't friends.
    async fn theirs(&self, me: String, friend: String) -> Result<Option<Theirs>> {
        self.with(move |db| {
            let db = db.transaction()?;
            if !are_friends(&db, &friend, &me)? {
                return Ok(None);
            }
            let mut rows = db.prepare_cached(&format!(
                "SELECT what, text, place FROM profile WHERE person = ?1 AND {SHOWN}"
            ))?;
            let mut rows = rows.query([&friend, &me])?;
            let mut things = Vec::new();
            while let Some(row) = rows.next()? {
                things.push(said(row)?);
            }
            let name = name(&db, &friend)?;
            Ok(Some(Theirs { name, things }))
        })
        .await
    }

    async fn edit(&self, me: String, edit: Edit, place: Option<Place>) -> Result<Edited> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let went = change(&turn, &me, edit, place)?;
            // Something turned down can be half done by then.
            if went == Edited::Done {
                turn.commit()?;
            }
            Ok(went)
        })
        .await
    }
}

fn whole_page(db: &Connection, me: &str) -> Result<Mine> {
    let mut things = Vec::new();
    let mut rows = db.prepare_cached(
        "SELECT what, text, place, everyone FROM profile WHERE person = ?1 ORDER BY what",
    )?;
    let mut rows = rows.query([me])?;
    while let Some(row) = rows.next()? {
        let said = said(row)?;
        let groups = names(
            db,
            "SELECT name FROM friend_groups JOIN shown ON in_group = id
             WHERE shown.person = ?1 AND what = ?2 ORDER BY name",
            [me, &said.what],
        )?;
        let everyone = row.get(3)?;
        let shown = Shown { everyone, groups };
        things.push(Filled { said, shown });
    }
    let mut groups = Vec::new();
    let called = "SELECT name FROM friend_groups WHERE person = ?1 ORDER BY name";
    for name in names(db, called, [me])? {
        let friends = members(db, me, &name)?;
        groups.push(Group { name, friends });
    }
    Ok(Mine {
        name: name(db, me)?,
        things,
        groups,
    })
}

fn change(turn: &Transaction, me: &str, edit: Edit, place: Option<Place>) -> Result<Edited> {
    match edit {
        Edit::Fill { what, text } => say(turn, me, &what, &text),
        Edit::Dress { things } => {
            for (what, text) in things {
                let went = match text {
                    Some(text) => say(turn, me, &what, &text)?,
                    None => {
                        take_off(turn, me, &what)?;
                        Edited::Done
                    }
                };
                if went != Edited::Done {
                    return Ok(went);
                }
            }
            Ok(Edited::Done)
        }
        Edit::Live { .. } => {
            let Some(place) = place else {
                return Ok(wrong("Astral doesn't know that place."));
            };
            let whole = serde_json::to_string(&place)?;
            fill(turn, me, LOCATION, &place.label(), Some(&whole), false)?;
            fill(turn, me, TIMEZONE, &place.timezone, None, false)?;
            Ok(Edited::Done)
        }
        Edit::Clear { what } => Ok(done(take_off(turn, me, &what)?)),
        Edit::Show { what, to } => show(turn, me, &what, &to),
        Edit::Join { group, friends } => join(turn, me, &group, &friends),
        Edit::Leave { group, friends } => {
            let Some(id) = group_id(turn, me, &group)? else {
                return Ok(Edited::NoGroup { group });
            };
            let mut left = 0;
            for friend in friends {
                let leave = "DELETE FROM members WHERE in_group = ?1 AND friend = ?2";
                left += turn.execute(leave, [&id, &friend])?;
            }
            Ok(done(left))
        }
        Edit::Rename { group, to } => rename(turn, me, group, &to),
        Edit::Drop { group } => {
            let drop = "DELETE FROM friend_groups WHERE person = ?1 AND name = ?2";
            match turn.execute(drop, [me, group.trim()])? {
                0 => Ok(Edited::NoGroup { group }),
                _ => Ok(Edited::Done),
            }
        }
    }
}

fn say(turn: &Transaction, me: &str, what: &str, text: &str) -> Result<Edited> {
    let Some(thing) = Thing::called(what) else {
        return Ok(wrong("A profile has no such thing."));
    };
    match thing.good(text) {
        Ok(text) => fill(turn, me, thing.word, &text, None, thing.starts_shown())?,
        Err(why) => return Ok(wrong(&why)),
    }
    Ok(Edited::Done)
}

fn take_off(turn: &Transaction, me: &str, what: &str) -> Result<usize> {
    let clear = "DELETE FROM profile WHERE person = ?1 AND what = ?2";
    Ok(turn.execute(clear, [me, what])?)
}

fn rename(turn: &Transaction, me: &str, group: String, to: &str) -> Result<Edited> {
    let to = match good_group(to) {
        Ok(to) => to,
        Err(why) => return Ok(wrong(&why)),
    };
    let Some(id) = group_id(turn, me, &group)? else {
        return Ok(Edited::NoGroup { group });
    };
    if group_id(turn, me, &to)?.is_some_and(|other| other != id) {
        return Ok(wrong(&format!("You have a group called {to} already.")));
    }
    let rename = "UPDATE friend_groups SET name = ?2 WHERE id = ?1";
    turn.execute(rename, [&id, &to])?;
    Ok(Edited::Done)
}

/// Who sees it stays as it was, when it was there already.
pub(crate) fn fill(
    turn: &Transaction,
    me: &str,
    what: &str,
    text: &str,
    place: Option<&str>,
    everyone: bool,
) -> Result<()> {
    turn.execute(
        "INSERT INTO profile (person, what, text, place, everyone) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (person, what) DO UPDATE SET text = excluded.text, place = excluded.place",
        params![me, what, text, place, everyone],
    )?;
    Ok(())
}

fn show(turn: &Transaction, me: &str, what: &str, to: &Shown) -> Result<Edited> {
    let everyone = "UPDATE profile SET everyone = ?3 WHERE person = ?1 AND what = ?2";
    if turn.execute(everyone, params![me, what, to.everyone])? == 0 {
        return Ok(Edited::Gone);
    }
    turn.execute(
        "DELETE FROM shown WHERE person = ?1 AND what = ?2",
        [me, what],
    )?;
    for group in &to.groups {
        let Some(id) = group_id(turn, me, group)? else {
            let group = group.clone();
            return Ok(Edited::NoGroup { group });
        };
        let show = "INSERT OR IGNORE INTO shown (person, what, in_group) VALUES (?1, ?2, ?3)";
        turn.execute(show, [me, what, &id])?;
    }
    Ok(Edited::Done)
}

fn join(turn: &Transaction, me: &str, group: &str, friends: &[String]) -> Result<Edited> {
    let name = match good_group(group) {
        Ok(name) => name,
        Err(why) => return Ok(wrong(&why)),
    };
    let id = match group_id(turn, me, &name)? {
        Some(id) => id,
        None => {
            let many = "SELECT count(*) FROM friend_groups WHERE person = ?1";
            if turn.query_row(many, [me], |row| row.get::<_, i64>(0))? >= MOST_GROUPS {
                return Ok(Edited::TooMany);
            }
            let id = Ulid::generate().to_string();
            let make = "INSERT INTO friend_groups (id, person, name) VALUES (?1, ?2, ?3)";
            turn.execute(make, [&id, me, &name])?;
            id
        }
    };
    for friend in friends {
        if !are_friends(turn, me, friend)? {
            return Ok(Edited::NotFriends);
        }
        let join = "INSERT OR IGNORE INTO members (in_group, friend) VALUES (?1, ?2)";
        turn.execute(join, [&id, friend])?;
    }
    Ok(Edited::Done)
}

fn group_id(db: &Connection, me: &str, group: &str) -> Result<Option<String>> {
    let id = "SELECT id FROM friend_groups WHERE person = ?1 AND name = ?2";
    let id = db.query_row(id, [me, group.trim()], |row| row.get(0));
    Ok(id.optional()?)
}

fn members(db: &Connection, me: &str, group: &str) -> Result<Vec<Other>> {
    let mut rows = db.prepare_cached(
        "SELECT people.id, people.name, friends.since FROM friend_groups
         JOIN members ON in_group = friend_groups.id
         JOIN people ON people.id = members.friend
         JOIN friends ON friends.person = ?1 AND friends.friend = people.id
         WHERE friend_groups.person = ?1 AND friend_groups.name = ?2
         ORDER BY people.name COLLATE NOCASE, people.id",
    )?;
    let members = rows.query_map([me, group], |row| {
        Ok(Other {
            id: row.get(0)?,
            name: row.get(1)?,
            since: row.get(2)?,
            status: None,
            picture: None,
            look: BTreeMap::new(),
        })
    })?;
    Ok(members.collect::<rusqlite::Result<_>>()?)
}

fn names<const N: usize>(db: &Connection, which: &str, of: [&str; N]) -> Result<Vec<String>> {
    let mut rows = db.prepare_cached(which)?;
    let names = rows.query_map(params_from_iter(of), |row| row.get(0))?;
    Ok(names.collect::<rusqlite::Result<_>>()?)
}

fn name(db: &Connection, person: &str) -> Result<String> {
    let name = "SELECT name FROM people WHERE id = ?1";
    Ok(db.query_row(name, [person], |row| row.get(0))?)
}

fn said(row: &rusqlite::Row) -> Result<Said> {
    let place: Option<String> = row.get(2)?;
    Ok(Said {
        what: row.get(0)?,
        text: row.get(1)?,
        place: place
            .map(|place| serde_json::from_str(&place))
            .transpose()?,
    })
}

fn wrong(why: &str) -> Edited {
    let why = why.to_string();
    Edited::Wrong { why }
}

fn done(changed: usize) -> Edited {
    match changed {
        0 => Edited::Gone,
        _ => Edited::Done,
    }
}
