//! Pictures of the old server, made again like any other. Each is in the bucket before
//! anything here says so.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Result, ensure};
use shared::{BANNER, LARGEST_PICTURE, PICTURE, Thing};
use tokio::task::spawn_blocking;

use super::{Came, Copy, OldMessage, OldPerson, OldPicture, Went};
use crate::message_files::{self, New, Put, put_up};
use crate::pictures::{BANNER_DOTS, PICTURE_DOTS, hang_up};
use crate::remake::{Cut, Made, remake_part};
use crate::store::Store;

/// How the old client drew them, high over wide.
const SQUARE: f64 = 1.0;
const WIDE: f64 = 228.0 / 540.0;

pub(super) async fn on_profiles(
    copy: &Copy<'_>,
    people: &[OldPerson],
    went: &mut Went,
) -> Result<()> {
    for person in people {
        for (what, folder, shape, most, picture) in [
            (PICTURE, "avatar", SQUARE, PICTURE_DOTS, &person.picture),
            (BANNER, "banner", WIDE, BANNER_DOTS, &person.banner),
        ] {
            let Some(thing) = Thing::called(what) else {
                continue;
            };
            let version = picture.as_ref().map(OldPicture::version);
            let wanted = copy.store.old_picture(&person.id, thing, version.clone());
            let Some(owner) = wanted.await? else {
                continue;
            };
            let mut brought = true;
            if let Some(picture) = picture {
                let cut = Cut {
                    shape,
                    x: picture.x,
                    y: picture.y,
                    scale: picture.scale,
                };
                let cut = (!cut.is_plain()).then_some(cut);
                let file = file(copy, "users", &person.id, folder)?;
                brought = match made(file, cut, most).await? {
                    Some(made) => {
                        let (store, shown) = (copy.store, !person.hidden);
                        let owner = owner.clone();
                        let up = hang_up(store, copy.bucket, owner, thing, made, shown);
                        up.await?.is_ok()
                    }
                    None => false,
                };
                match brought {
                    true => went.numbers.pictures += 1,
                    false => went.numbers.lost_pictures += 1,
                }
            } else {
                copy.store.take_down(owner.clone(), thing).await?;
            }
            // One that doesn't open isn't tried again until there is another.
            copy.store
                .old_picture_is(&person.id, thing, version)
                .await?;
            if brought {
                went.came.push(Came::Person { person: owner });
            }
        }
    }
    Ok(())
}

/// The versions of those in new messages. One that couldn't be brought isn't in it.
pub(super) async fn in_messages(
    copy: &Copy<'_>,
    messages: &[OldMessage],
    went: &mut Went,
) -> Result<HashMap<String, Option<String>>> {
    let mut there = HashMap::new();
    let with = messages.iter().filter(|one| one.picture && !one.deleted);
    for message in with {
        if !copy.store.old_is_new(message.id.clone()).await? {
            continue;
        }
        let Some(writer) = copy.store.old_person(message.from.clone()).await? else {
            continue;
        };
        let file = file(copy, "messages", &message.id, "image")?;
        let Some(made) = made(file, None, message_files::DOTS).await? else {
            went.numbers.lost_pictures += 1;
            continue;
        };
        let new = New::picture(made);
        match put_up(copy.store, copy.bucket, copy.seal, writer, new).await? {
            Put::There(version) => drop(there.insert(message.id.clone(), Some(version))),
            Put::NoRoom(_) => went.numbers.lost_pictures += 1,
            // It goes on here the next time.
            Put::Not(why) => return Err(why),
        }
    }
    Ok(there)
}

fn file(copy: &Copy, kind: &str, id: &str, name: &str) -> Result<PathBuf> {
    let plain = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric());
    ensure!(plain, "an old id isn't one");
    Ok(copy.folder.join(kind).join(id).join(name))
}

/// None when it isn't there or doesn't open.
async fn made(file: PathBuf, cut: Option<Cut>, most: u32) -> Result<Option<Made>> {
    let given = match tokio::fs::read(file).await {
        Ok(given) => given,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(why) => return Err(why.into()),
    };
    let made = move || remake_part(&given, cut, most, LARGEST_PICTURE as usize);
    Ok(spawn_blocking(made).await?.ok())
}

impl Store {
    /// Whose it is, when it's another one than the last time and they still want it from
    /// there: an account that waits, or one that never had any.
    async fn old_picture(
        &self,
        old: &str,
        thing: &'static Thing,
        version: Option<String>,
    ) -> Result<Option<String>> {
        let old = old.to_string();
        self.with(move |db| {
            let wanted = format!(
                "SELECT person FROM old_people JOIN people ON people.id = person
                 WHERE old_people.id = ?1 AND {0} IS NOT ?2
                 AND (waits OR ({0} IS NULL AND NOT EXISTS (
                     SELECT 1 FROM profile
                     WHERE profile.person = people.id AND what = '{0}')))",
                thing.word
            );
            let mut wanted = db.prepare_cached(&wanted)?;
            let mut wanted = wanted.query(rusqlite::params![old, version])?;
            Ok(wanted.next()?.map(|row| row.get(0)).transpose()?)
        })
        .await
    }

    async fn old_picture_is(
        &self,
        old: &str,
        thing: &'static Thing,
        version: Option<String>,
    ) -> Result<()> {
        let old = old.to_string();
        self.with(move |db| {
            let is = format!("UPDATE old_people SET {} = ?2 WHERE id = ?1", thing.word);
            db.execute(&is, rusqlite::params![old, version])?;
            Ok(())
        })
        .await
    }

    async fn take_down(&self, person: String, thing: &'static Thing) -> Result<()> {
        self.with(move |db| {
            let down = "DELETE FROM profile WHERE person = ?1 AND what = ?2";
            db.execute(down, [person.as_str(), thing.word])?;
            Ok(())
        })
        .await
    }
}
