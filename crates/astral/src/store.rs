use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use shared::{Device, Role, fingerprint, new_secret};
use ulid::Ulid;

/// How the file got to be what it is. A new step goes at the end, and an old one never
/// changes: files that took it are out there.
const STEPS: [&str; 12] = [
    include_str!("schema/1.sql"),
    include_str!("schema/2.sql"),
    include_str!("schema/3.sql"),
    include_str!("schema/4.sql"),
    include_str!("schema/5.sql"),
    include_str!("schema/6.sql"),
    include_str!("schema/7.sql"),
    include_str!("schema/8.sql"),
    include_str!("schema/9.sql"),
    include_str!("schema/10.sql"),
    include_str!("schema/11.sql"),
    include_str!("schema/12.sql"),
];
// Signing in lasts until it goes unused for this long.
const UNUSED: i64 = 30 * 24 * 60 * 60;
const WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub id: String,
    pub name: String,
}

/// Someone, on one of their devices.
#[derive(Debug, PartialEq, Eq)]
pub struct Session {
    pub person: Person,
    pub role: Role,
    /// The id of the device.
    pub device: String,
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
        // What is deleted is overwritten too.
        db.pragma_update(None, "secure_delete", true)?;
        prepare(&mut db)?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
        })
    }

    pub async fn check(&self) -> Result<()> {
        self.with(|db| Ok(db.query_row("SELECT 1", [], |_| Ok(()))?))
            .await
    }

    /// The person with this Discord account.
    pub async fn find(&self, discord: String) -> Result<Option<Person>> {
        self.with(move |db| {
            let found = db.query_row(
                "SELECT id, name FROM people WHERE discord = ?1",
                [&discord],
                person,
            );
            Ok(found.optional()?)
        })
        .await
    }

    /// Someone new. If they joined a moment ago on another device, they stay who they were.
    pub async fn join(&self, discord: String, name: String) -> Result<Person> {
        self.with(move |db| {
            let turn = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            turn.execute(
                "INSERT INTO people (id, discord, name, joined, code) VALUES (?1, ?2, ?3, ?4,
                     printf('%04d-%04d-%04d-%04d',
                         abs(random() % 10000), abs(random() % 10000),
                         abs(random() % 10000), abs(random() % 10000)))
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

    /// A new key for one device. This is the only time the key itself is seen.
    pub async fn sign_in(&self, person: String, device: Device) -> Result<String> {
        let key = new_secret()?;
        let kept = fingerprint(&key);
        self.with(move |db| {
            let now = now()?;
            let old = "DELETE FROM sessions WHERE used + lasts < ?1 OR until <= ?1";
            db.execute(old, [now])?;
            db.execute(
                "INSERT INTO sessions (key, id, person, device, kind, made, used, lasts)
                 VALUES (?1, lower(hex(randomblob(8))), ?2, ?3, ?4, ?5, ?5, ?6)",
                params![kept, person, device.name, device.kind.word(), now, UNUSED],
            )?;
            Ok(())
        })
        .await?;
        Ok(key)
    }

    /// Whose key this is. A browser's is no good here.
    pub async fn whose(&self, key: &str) -> Result<Option<Session>> {
        let kept = fingerprint(key);
        self.with(move |db| {
            let now = now()?;
            let found = db
                .query_row(
                    "SELECT people.id, people.name, people.role, sessions.id FROM sessions
                     JOIN people ON people.id = sessions.person
                     WHERE sessions.key = ?1 AND used + lasts >= ?2
                         AND kind IN ('pc', 'laptop')",
                    params![kept, now],
                    |row| {
                        Ok(Session {
                            person: person(row)?,
                            role: role(row, 2)?,
                            device: row.get(3)?,
                        })
                    },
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
    pub(crate) async fn with<T: Send + 'static>(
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
    let format: i64 = turn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let Some(missing) = STEPS.get(usize::try_from(format)?..) else {
        bail!("astral.db has format {format}, from a newer Astral; update this one");
    };
    for step in missing {
        turn.execute_batch(step)?;
    }
    turn.pragma_update(None, "user_version", STEPS.len() as i64)?;
    Ok(turn.commit()?)
}

pub(crate) fn role(row: &Row, column: usize) -> rusqlite::Result<Role> {
    let role: Option<String> = row.get(column)?;
    Ok(match role.as_deref() {
        Some("owner") => Role::Owner,
        Some("admin") => Role::Admin,
        _ => Role::None,
    })
}

// SQLite has no unsigned numbers, and nothing below zero is ever written.
pub(crate) fn whole(row: &Row, column: usize) -> rusqlite::Result<u64> {
    Ok(row.get::<_, i64>(column)?.max(0) as u64)
}

fn person(row: &Row) -> rusqlite::Result<Person> {
    Ok(Person {
        id: row.get(0)?,
        name: row.get(1)?,
    })
}

pub(crate) fn now() -> Result<i64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64)
}

/// The same in thousandths of a second.
pub(crate) fn millis() -> Result<i64> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH)?;
    Ok(i64::try_from(since.as_millis())?)
}

#[cfg(test)]
mod tests {
    use shared::Kind;

    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path()).unwrap();
        (folder, store)
    }

    async fn join(store: &Store, discord: &str, name: &str) -> Person {
        let join = store.join(discord.to_string(), name.to_string());
        join.await.unwrap()
    }

    async fn sign_in(store: &Store, person: &Person) -> String {
        let device = Device::new("Inn", Kind::Laptop);
        store.sign_in(person.id.clone(), device).await.unwrap()
    }

    async fn last_used(store: &Store, seconds: i64) {
        let age = move |db: &mut Connection| {
            db.execute("UPDATE sessions SET used = ?1", [seconds])?;
            Ok(())
        };
        store.with(age).await.unwrap();
    }

    #[tokio::test]
    async fn coming_back_is_the_same_person_with_the_same_name() {
        let (folder, store) = store();
        assert_eq!(store.find("7".to_string()).await.unwrap(), None);
        let anju = join(&store, "7", "Anju").await;
        drop(store);

        let store = Store::open(folder.path()).unwrap();
        assert_eq!(
            store.find("7".to_string()).await.unwrap(),
            Some(anju.clone())
        );
        assert_eq!(join(&store, "7", "Other").await, anju);
    }

    #[tokio::test]
    async fn two_people_can_have_the_same_name() {
        let (_folder, store) = store();
        let one = join(&store, "7", "Anju").await;
        let other = join(&store, "8", "Anju").await;

        assert_eq!(one.name, other.name);
        assert_ne!(one.id, other.id);
    }

    #[tokio::test]
    async fn a_key_opens_one_persons_door_and_is_not_kept() {
        let (_folder, store) = store();
        let anju = join(&store, "7", "Anju").await;
        let key = sign_in(&store, &anju).await;

        assert_eq!(store.whose(&key).await.unwrap().unwrap().person, anju);
        assert_eq!(store.whose("guess").await.unwrap(), None);
        let row = |db: &mut Connection| {
            let row = "SELECT key, device, kind FROM sessions";
            Ok(db.query_row(row, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?)
        };
        let (kept, device, kind): (String, String, String) = store.with(row).await.unwrap();
        assert_eq!((device.as_str(), kind.as_str()), ("Inn", "laptop"));
        assert_ne!(kept, key);
        assert_eq!(store.whose(&kept).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_key_nobody_used_for_a_month_is_no_good() {
        let (_folder, store) = store();
        let anju = join(&store, "7", "Anju").await;
        let key = sign_in(&store, &anju).await;
        last_used(&store, now().unwrap() - UNUSED - 1).await;

        assert_eq!(store.whose(&key).await.unwrap(), None);
    }

    #[tokio::test]
    async fn being_on_for_a_month_is_using_the_key() {
        let (_folder, store) = store();
        let anju = join(&store, "7", "Anju").await;
        let key = sign_in(&store, &anju).await;
        let session = store.whose(&key).await.unwrap().unwrap();
        last_used(&store, now().unwrap() - UNUSED - 1).await;

        assert!(store.still_on(session.device).await.unwrap());
        assert!(store.whose(&key).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_file_from_before_friends_keeps_everyone_and_gives_them_a_code() {
        let folder = tempfile::tempdir().unwrap();
        let old = Connection::open(folder.path().join("astral.db")).unwrap();
        old.execute_batch(STEPS[0]).unwrap();
        old.execute_batch(
            "PRAGMA user_version = 1;
             INSERT INTO people VALUES ('a', '7', 'Anju', 1), ('b', '8', 'Kafei', 2);",
        )
        .unwrap();
        drop(old);

        let store = Store::open(folder.path()).unwrap();
        assert_eq!(store.find("7".to_string()).await.unwrap().unwrap().id, "a");
        let codes = |db: &mut Connection| {
            let mut rows = db.prepare("SELECT DISTINCT code FROM people")?;
            let codes = rows.query_map([], |row| row.get(0))?;
            Ok(codes.collect::<rusqlite::Result<Vec<String>>>()?)
        };
        let codes = store.with(codes).await.unwrap();
        assert_eq!(codes.len(), 2);
        for code in codes {
            assert_eq!(shared::friend_code(&code), Some(code));
        }
    }

    #[tokio::test]
    async fn a_file_from_before_profiles_keeps_everything() {
        let folder = tempfile::tempdir().unwrap();
        let old = Connection::open(folder.path().join("astral.db")).unwrap();
        for step in &STEPS[..3] {
            old.execute_batch(step).unwrap();
        }
        old.execute_batch(
            "PRAGMA user_version = 3;
             INSERT INTO people (id, discord, name, joined, code, status) VALUES
                 ('a', '7', 'Anju', 1, '1111-1111-1111-1111', 'away'),
                 ('b', '8', 'Kafei', 2, '2222-2222-2222-2222', 'online'),
                 ('c', '9', 'Sakon', 3, '3333-3333-3333-3333', 'dnd');
             INSERT INTO friends VALUES ('a', 'b', 4), ('b', 'a', 4);
             INSERT INTO requests VALUES ('c', 'b', 5);
             INSERT INTO blocks VALUES ('a', 'c', 6);
             INSERT INTO sessions (key, person, device, kind, made, used)
                 VALUES ('k', 'a', 'Inn', 'pc', 7, 8);",
        )
        .unwrap();
        let everything = |db: &Connection| {
            let mut all = Vec::new();
            for table in [
                "id, discord, name, joined, code, status FROM people",
                "* FROM friends",
                "* FROM requests",
                "* FROM blocks",
                "key, person, device, kind, made, used FROM sessions",
            ] {
                let mut rows = db.prepare(&format!("SELECT {table}")).unwrap();
                let wide = rows.column_count();
                let mut rows = rows.query([]).unwrap();
                while let Some(row) = rows.next().unwrap() {
                    let row = (0..wide).map(|column| row.get_unwrap(column));
                    all.push(row.collect::<Vec<rusqlite::types::Value>>());
                }
            }
            all
        };
        let before = everything(&old);
        assert_eq!(before.len(), 8);
        drop(old);

        let store = Store::open(folder.path()).unwrap();
        let after = store.with(move |db| Ok(everything(db))).await.unwrap();
        assert_eq!(after, before);
    }

    #[tokio::test]
    async fn a_picture_from_before_space_counted_is_known() {
        let folder = tempfile::tempdir().unwrap();
        let old = Connection::open(folder.path().join("astral.db")).unwrap();
        for step in &STEPS[..6] {
            old.execute_batch(step).unwrap();
        }
        old.execute_batch(
            "PRAGMA user_version = 6;
             INSERT INTO people (id, discord, name, joined, code, status)
                 VALUES ('a', '7', 'Anju', 1, '1111-1111-1111-1111', 'online');
             INSERT INTO profile (person, what, text, everyone)
                 VALUES ('a', 'about', 'Hello', 1), ('a', 'banner', '01ABC.png', 1);",
        )
        .unwrap();
        drop(old);

        let store = Store::open(folder.path()).unwrap();
        let files = |db: &mut Connection| {
            let files = "SELECT group_concat(file || what || (size IS NULL)) FROM files";
            Ok(db.query_row(files, [], |row| row.get::<_, String>(0))?)
        };
        let files = store.with(files).await.unwrap();
        assert_eq!(files, "a/01ABC.pngbanner1");
    }

    #[tokio::test]
    async fn whoever_was_signed_in_before_the_website_still_is() {
        let folder = tempfile::tempdir().unwrap();
        let old = Connection::open(folder.path().join("astral.db")).unwrap();
        for step in &STEPS[..10] {
            old.execute_batch(step).unwrap();
        }
        old.execute_batch(
            "PRAGMA user_version = 10;
             INSERT INTO people (id, discord, name, joined, code, status)
                 VALUES ('a', '7', 'Anju', 1, '1111-1111-1111-1111', 'online');",
        )
        .unwrap();
        for (key, name) in [("one", "Inn"), ("two", "Kitchen")] {
            let session = "INSERT INTO sessions (key, person, device, kind, made, used)
                VALUES (?1, 'a', ?2, 'pc', 1, ?3)";
            let now = now().unwrap();
            old.execute(session, params![fingerprint(key), name, now])
                .unwrap();
        }
        drop(old);

        let store = Store::open(folder.path()).unwrap();
        let one = store.whose("one").await.unwrap().unwrap();
        let two = store.whose("two").await.unwrap().unwrap();
        assert_eq!((&*one.person.id, &*two.person.id), ("a", "a"));
        assert_ne!(one.device, two.device);
        assert!(!store.themes("a".to_string()).await.unwrap().wallpapers);
    }

    #[tokio::test]
    async fn a_file_from_a_newer_astral_is_left_alone() {
        let (folder, store) = store();
        let newer = |db: &mut Connection| Ok(db.pragma_update(None, "user_version", 99)?);
        store.with(newer).await.unwrap();

        assert!(Store::open(folder.path()).is_err());
    }
}
