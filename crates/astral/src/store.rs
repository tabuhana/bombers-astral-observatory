use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use shared::{fingerprint, new_secret};
use ulid::Ulid;

const FORMAT: i64 = 1;
// Signing in lasts until it goes unused for this long.
const UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub id: String,
    pub name: String,
}

/// Everything Astral keeps, in one file.
#[derive(Clone)]
pub struct Store {
    db: Arc<Mutex<Connection>>,
}

impl Store {
    pub fn open(folder: &Path) -> Result<Self> {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("could not make {}", folder.display()))?;
        let mut db = Connection::open(folder.join("astral.db"))?;
        db.busy_timeout(WAIT)?;
        db.pragma_update(None, "journal_mode", "wal")?;
        db.pragma_update(None, "foreign_keys", true)?;
        prepare(&mut db)?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
        })
    }

    pub async fn check(&self) -> Result<()> {
        self.with(|db| Ok(db.query_row("SELECT 1", [], |_| Ok(()))?))
            .await
    }

    /// The person with this Discord account, made the first time they come.
    pub async fn welcome(&self, discord: String, name: String) -> Result<Person> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            turn.execute(
                "INSERT INTO people (id, discord, name, joined) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (discord) DO NOTHING",
                params![Ulid::generate().to_string(), discord, name, now()?],
            )?;
            let person = turn.query_row(
                "SELECT id, name FROM people WHERE discord = ?1",
                [&discord],
                person,
            )?;
            turn.commit()?;
            Ok(person)
        })
        .await
    }

    /// A new key for one computer. This is the only time the key itself is seen.
    pub async fn sign_in(&self, person: String) -> Result<String> {
        let key = new_secret()?;
        let kept = fingerprint(&key);
        self.with(move |db| {
            let now = now()?;
            db.execute("DELETE FROM sessions WHERE used < ?1", [stale(now)])?;
            db.execute(
                "INSERT INTO sessions (key, person, made, used) VALUES (?1, ?2, ?3, ?3)",
                params![kept, person, now],
            )?;
            Ok(())
        })
        .await?;
        Ok(key)
    }

    /// Whose key this is.
    pub async fn whose(&self, key: &str) -> Result<Option<Person>> {
        let kept = fingerprint(key);
        self.with(move |db| {
            let now = now()?;
            let found = db
                .query_row(
                    "SELECT people.id, people.name FROM sessions
                     JOIN people ON people.id = sessions.person
                     WHERE sessions.key = ?1 AND sessions.used >= ?2",
                    params![kept, stale(now)],
                    person,
                )
                .optional()?;
            if found.is_some() {
                db.execute(
                    "UPDATE sessions SET used = ?2 WHERE key = ?1",
                    params![kept, now],
                )?;
            }
            Ok(found)
        })
        .await
    }

    // The disk can be slow, so it never holds up the other connections.
    async fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            work(&mut db.lock().unwrap_or_else(PoisonError::into_inner))
        })
        .await?
    }
}

fn prepare(db: &mut Connection) -> Result<()> {
    let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match turn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))? {
        0 => {
            turn.execute_batch(include_str!("schema.sql"))?;
            turn.pragma_update(None, "user_version", FORMAT)?;
        }
        FORMAT => {}
        newer => bail!("astral.db has format {newer}, from a newer Astral; update this one"),
    }
    Ok(turn.commit()?)
}

fn person(row: &rusqlite::Row) -> rusqlite::Result<Person> {
    Ok(Person {
        id: row.get(0)?,
        name: row.get(1)?,
    })
}

fn now() -> Result<i64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64)
}

fn stale(now: i64) -> i64 {
    now - UNUSED.as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path()).unwrap();
        (folder, store)
    }

    async fn come(store: &Store, discord: &str, name: &str) -> Person {
        let come = store.welcome(discord.to_string(), name.to_string());
        come.await.unwrap()
    }

    #[tokio::test]
    async fn coming_back_is_the_same_person_with_the_same_name() {
        let (folder, store) = store();
        let anju = come(&store, "7", "Anju").await;
        let kafei = come(&store, "8", "Kafei").await;
        assert_ne!(anju.id, kafei.id);
        drop(store);

        let store = Store::open(folder.path()).unwrap();
        assert_eq!(come(&store, "7", "Other").await, anju);
    }

    #[tokio::test]
    async fn a_key_opens_one_persons_door_and_is_not_kept() {
        let (_folder, store) = store();
        let anju = come(&store, "7", "Anju").await;
        let key = store.sign_in(anju.id.clone()).await.unwrap();

        assert_eq!(store.whose(&key).await.unwrap(), Some(anju));
        assert_eq!(store.whose("guess").await.unwrap(), None);
        let kept: String = store
            .with(|db| Ok(db.query_row("SELECT key FROM sessions", [], |row| row.get(0))?))
            .await
            .unwrap();
        assert_ne!(kept, key);
        assert_eq!(store.whose(&kept).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_key_nobody_used_for_a_month_is_no_good() {
        let (_folder, store) = store();
        let anju = come(&store, "7", "Anju").await;
        let key = store.sign_in(anju.id).await.unwrap();
        let long_ago = stale(now().unwrap()) - 1;
        let age = move |db: &mut Connection| {
            db.execute("UPDATE sessions SET used = ?1", [long_ago])?;
            Ok(())
        };
        store.with(age).await.unwrap();

        assert_eq!(store.whose(&key).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_file_from_a_newer_astral_is_left_alone() {
        let (folder, store) = store();
        let newer = |db: &mut Connection| Ok(db.pragma_update(None, "user_version", 99)?);
        store.with(newer).await.unwrap();

        assert!(Store::open(folder.path()).is_err());
    }
}
