//! Someone's themes, for every device they sign in on. Astral only carries what one says,
//! and never writes it in the log.

use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde_json::Value;
use shared::{
    Entry, LONGEST_THEME, MOST_THEMES, Theme, ThemeChange, ThemeChanged, Themes, WORN, Wallpaper,
    Was, Worn, fingerprint, good_theme_key,
};

use crate::app::Astral;
use crate::pages::Happened;
use crate::problem::Problem;
use crate::seal::Seal;
use crate::store::{Session, Store, millis, whole};
use crate::wallpapers;

const NOT_ITS_KEY: &str = "That theme has no key that Astral can take.";
const NO_THEME: &str = "That is no theme.";
const TOO_LONG: &str = "That theme says too much.";
const TOO_MANY: &str = "That's as many themes as Astral keeps. Delete one first.";

pub async fn read(
    State(astral): State<Arc<Astral>>,
    session: Session,
    Path(key): Path<String>,
) -> Result<Result<Json<Theme>, StatusCode>, Problem> {
    let Some(seal) = astral.messages.seal() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let theme = astral.store.theme(seal.clone(), session.person.id, key);
    Ok(theme.await?.map(Json).ok_or(StatusCode::NOT_FOUND))
}

pub async fn change(
    State(astral): State<Arc<Astral>>,
    session: Session,
    Json(change): Json<ThemeChange>,
) -> Result<Result<Json<ThemeChanged>, StatusCode>, Problem> {
    let Some(seal) = astral.messages.seal() else {
        return Ok(Err(StatusCode::SERVICE_UNAVAILABLE));
    };
    let me = session.person.id;
    let changed = astral.store.change_theme(seal.clone(), me.clone(), change);
    let changed = changed.await?;
    if matches!(changed, ThemeChanged::Done { .. }) {
        astral.pictures.tidy_soon();
        astral.news.own(&me);
        astral.pages.tell(Happened::Look { person: me });
    }
    Ok(Ok(Json(changed)))
}

/// One that is there, without its words.
struct Kept {
    mark: String,
    wallpaper: Wallpaper,
    picked: Option<i64>,
}

impl Kept {
    fn was(&self) -> Was {
        Was {
            mark: self.mark.clone(),
            large: self.wallpaper.large().cloned(),
        }
    }

    /// Whether something would be lost that whoever changes it hasn't seen.
    fn is_other_than(&self, from: Option<&Was>) -> bool {
        let large = self.wallpaper.large();
        from.is_none_or(|from| {
            from.mark != self.mark || large.is_some() && from.large.as_ref() != large
        })
    }
}

enum There {
    Never,
    Gone,
    Kept(Kept),
}

/// From `mark, wallpaper, small, large, picked`, beginning at a column.
fn kept(row: &Row, at: usize) -> rusqlite::Result<Option<Kept>> {
    let Some(mark) = row.get(at)? else {
        return Ok(None);
    };
    Ok(Some(Kept {
        mark,
        wallpaper: wallpaper(row, at + 1)?,
        picked: row.get(at + 4)?,
    }))
}

fn wallpaper(row: &Row, at: usize) -> rusqlite::Result<Wallpaper> {
    let word: String = row.get(at)?;
    Ok(match word.as_str() {
        "there" => Wallpaper::There {
            small: row.get(at + 1)?,
            large: row.get(at + 2)?,
        },
        "none" => Wallpaper::None,
        _ => Wallpaper::NotSent,
    })
}

fn there(db: &Connection, me: &str, key: &str) -> Result<There> {
    let there = "SELECT mark, wallpaper, small, large, picked FROM themes
        WHERE person = ?1 AND key = ?2";
    let there = db.query_row(there, [me, key], |row| kept(row, 0));
    Ok(match there.optional()? {
        None => There::Never,
        Some(None) => There::Gone,
        Some(Some(kept)) => There::Kept(kept),
    })
}

fn place(me: &str, key: &str) -> String {
    format!("theme {me} {key}")
}

/// What is about to be there.
struct New<'a> {
    key: &'a str,
    text: String,
    wallpaper: Wallpaper,
    picked: Option<i64>,
}

fn put(db: &Connection, seal: &Seal, me: &str, new: New) -> Result<ThemeChanged> {
    let (word, small, large) = match &new.wallpaper {
        Wallpaper::NotSent => ("not-sent", None, None),
        Wallpaper::None => ("none", None, None),
        Wallpaper::There { small, large } => ("there", Some(small), Some(large)),
    };
    let mark = fingerprint(&new.text);
    let sealed = seal.seal(&place(me, new.key), new.text.as_bytes())?;
    db.execute(
        "INSERT OR REPLACE INTO themes
             (person, key, mark, sealed, wallpaper, small, large, picked)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![me, new.key, mark, sealed, word, small, large, new.picked],
    )?;
    wallpapers::settle(db, me)?;
    let large = large.cloned();
    Ok(done(Some(Was { mark, large })))
}

fn done(now: Option<Was>) -> ThemeChanged {
    ThemeChanged::Done { now, why: None }
}

fn no(why: &str) -> ThemeChanged {
    let why = why.to_string();
    ThemeChanged::No { why }
}

pub fn may_have_wallpapers(db: &Connection, me: &str) -> Result<bool> {
    let may = "SELECT wallpapers FROM people WHERE id = ?1";
    Ok(db.query_row(may, [me], |row| row.get(0))?)
}

/// As it's kept: always the same for the same theme.
fn text(words: &Value) -> Result<Result<String, ThemeChanged>> {
    if !words.is_object() {
        return Ok(Err(no(NO_THEME)));
    }
    let text = serde_json::to_string(words)?;
    Ok(match text.len() <= LONGEST_THEME {
        true => Ok(text),
        false => Err(no(TOO_LONG)),
    })
}

fn keep(
    db: &Connection,
    seal: &Seal,
    me: &str,
    (key, from): (&str, Option<Was>),
    (words, wallpaper): (Value, Wallpaper),
) -> Result<ThemeChanged> {
    if !good_theme_key(key) {
        return Ok(no(NOT_ITS_KEY));
    }
    let text = match text(&words)? {
        Ok(text) => text,
        Err(no) => return Ok(no),
    };
    let wallpaper = match may_have_wallpapers(db, me)? {
        true => wallpaper,
        false => Wallpaper::NotSent,
    };
    match there(db, me, key)? {
        There::Gone => return Ok(ThemeChanged::Gone),
        There::Kept(now) if now.mark == fingerprint(&text) && now.wallpaper == wallpaper => {
            return Ok(done(Some(now.was())));
        }
        There::Kept(now) if now.is_other_than(from.as_ref()) => {
            return Ok(ThemeChanged::Other { now: now.was() });
        }
        There::Kept(_) => {}
        There::Never => {
            let many = "SELECT count(*) FROM themes
                WHERE person = ?1 AND mark IS NOT NULL AND key <> ?2";
            let many = db.query_row(many, [me, WORN], |row| whole(row, 0))?;
            if many >= MOST_THEMES as u64 {
                return Ok(no(TOO_MANY));
            }
        }
    }
    let missing = wallpapers::missing(db, me, &wallpaper)?;
    if !missing.is_empty() {
        return Ok(ThemeChanged::Send { missing });
    }
    let new = New {
        key,
        text,
        wallpaper,
        picked: None,
    };
    put(db, seal, me, new)
}

fn delete(db: &Connection, me: &str, key: &str, from: Option<Was>) -> Result<ThemeChanged> {
    if !good_theme_key(key) {
        return Ok(no(NOT_ITS_KEY));
    }
    match there(db, me, key)? {
        There::Kept(now) if now.is_other_than(from.as_ref()) => {
            return Ok(ThemeChanged::Other { now: now.was() });
        }
        There::Kept(_) => {}
        There::Gone | There::Never => return Ok(done(None)),
    }
    db.execute(
        "INSERT OR REPLACE INTO themes (person, key) VALUES (?1, ?2)",
        [me, key],
    )?;
    let own = "UPDATE sessions SET own = '' WHERE person = ?1 AND own = 'own-' || ?2";
    db.execute(own, [me, key])?;
    wallpapers::settle(db, me)?;
    Ok(done(None))
}

fn wear(
    db: &Connection,
    seal: &Seal,
    me: &str,
    picked: i64,
    (words, wallpaper): (Value, Wallpaper),
) -> Result<ThemeChanged> {
    let text = match text(&words)? {
        Ok(text) => text,
        Err(no) => return Ok(no),
    };
    let wallpaper = match may_have_wallpapers(db, me)? {
        true => wallpaper,
        false => Wallpaper::NotSent,
    };
    // A clock that is ahead doesn't win for as long as it is.
    let picked = picked.min(millis()?);
    if let There::Kept(now) = there(db, me, WORN)?
        && now.picked.is_some_and(|before| before > picked)
    {
        let same = now.mark == fingerprint(&text) && now.wallpaper == wallpaper;
        return Ok(match same {
            true => done(Some(now.was())),
            false => ThemeChanged::Other { now: now.was() },
        });
    }
    let missing = wallpapers::missing(db, me, &wallpaper)?;
    if !missing.is_empty() {
        return Ok(ThemeChanged::Send { missing });
    }
    let new = New {
        key: WORN,
        text,
        wallpaper,
        picked: Some(picked),
    };
    put(db, seal, me, new)
}

fn switch(db: &Connection, me: &str, on: bool) -> Result<ThemeChanged> {
    let switch = "UPDATE people SET wallpapers = ?2 WHERE id = ?1";
    db.execute(switch, params![me, on])?;
    if !on {
        db.execute(
            "UPDATE themes SET wallpaper = 'not-sent', small = NULL, large = NULL
             WHERE person = ?1",
            [me],
        )?;
        wallpapers::settle(db, me)?;
        wallpapers::none_waits(db, me)?;
    }
    Ok(done(None))
}

impl Store {
    pub async fn themes(&self, me: String) -> Result<Themes> {
        self.with(move |db| {
            let mut themes = Themes {
                wallpapers: may_have_wallpapers(db, &me)?,
                worn: None,
                themes: Vec::new(),
                gone: Vec::new(),
                you: me.clone(),
            };
            let mut rows = db.prepare_cached(
                "SELECT key, mark, wallpaper, small, large, picked FROM themes
                 WHERE person = ?1 ORDER BY key",
            )?;
            let mut rows = rows.query([&me])?;
            while let Some(row) = rows.next()? {
                let key: String = row.get(0)?;
                match kept(row, 1)? {
                    None => themes.gone.push(key),
                    Some(now) if key == WORN => {
                        themes.worn = Some(Worn {
                            mark: now.mark,
                            picked: now.picked.unwrap_or(0),
                            wallpaper: now.wallpaper,
                        });
                    }
                    Some(now) => themes.themes.push(Entry {
                        key,
                        mark: now.mark,
                        wallpaper: now.wallpaper,
                    }),
                }
            }
            Ok(themes)
        })
        .await
    }

    pub async fn theme(&self, seal: Arc<Seal>, me: String, key: String) -> Result<Option<Theme>> {
        self.with(move |db| {
            let theme = "SELECT mark, sealed, wallpaper, small, large FROM themes
                WHERE person = ?1 AND key = ?2 AND mark IS NOT NULL";
            let theme = db.query_row(theme, [&me, &key], |row| {
                let sealed: Vec<u8> = row.get(1)?;
                Ok((row.get(0)?, sealed, wallpaper(row, 2)?))
            });
            let Some((mark, sealed, wallpaper)) = theme.optional()? else {
                return Ok(None);
            };
            let words = seal.open(&place(&me, &key), &sealed)?;
            Ok(Some(Theme {
                mark,
                words: serde_json::from_slice(&words)?,
                wallpaper,
            }))
        })
        .await
    }

    async fn change_theme(
        &self,
        seal: Arc<Seal>,
        me: String,
        change: ThemeChange,
    ) -> Result<ThemeChanged> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let changed = match change {
                ThemeChange::Keep {
                    key,
                    from,
                    words,
                    wallpaper,
                } => keep(&turn, &seal, &me, (&key, from), (words, wallpaper))?,
                ThemeChange::Delete { key, from } => delete(&turn, &me, &key, from)?,
                ThemeChange::Wear {
                    picked,
                    words,
                    wallpaper,
                } => wear(&turn, &seal, &me, picked, (words, wallpaper))?,
                ThemeChange::Wallpapers { on } => switch(&turn, &me, on)?,
            };
            turn.commit()?;
            Ok(changed)
        })
        .await
    }
}
