use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Result, ensure};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use shared::{Found, Look, Place};
use tokio::task::spawn_blocking;
use tokio::time::sleep;

use crate::app::Astral;
use crate::problem::Problem;
use crate::store::{Session, now};
use crate::town_list::{Files, build};

const FRESH: i64 = 30 * 24 * 60 * 60;
const LOOK_AGAIN: Duration = Duration::from_secs(24 * 60 * 60);
const TRY_AGAIN: Duration = Duration::from_secs(60 * 60);
const PATIENCE: Duration = Duration::from_secs(10 * 60);
const MOST: usize = 8;
const LONGEST_NAME: usize = 100;

/// Where the list of towns comes from.
pub struct Source {
    pub site: String,
    /// A list with fewer towns than this is a broken one.
    pub fewest: i64,
    /// In bytes, for a file as it comes and for what is inside the zip.
    pub largest: u64,
}

impl Default for Source {
    fn default() -> Self {
        Self {
            site: "https://download.geonames.org/export/dump".to_string(),
            fewest: 100_000,
            largest: 256 * 1024 * 1024,
        }
    }
}

/// The towns of the world. Apart from everything else Astral keeps, because it can
/// always be fetched again.
#[derive(Clone)]
pub struct Places {
    file: PathBuf,
    source: Arc<Source>,
    towns: Arc<Mutex<Option<Connection>>>,
}

pub async fn look(
    State(astral): State<Arc<Astral>>,
    _: Session,
    Json(look): Json<Look>,
) -> Result<Result<Json<Vec<Found>>, StatusCode>, Problem> {
    let found = match look {
        Look::Called { name } => astral.places.called(name).await?,
        Look::Near {
            latitude,
            longitude,
        } => astral.places.near(latitude, longitude).await?,
    };
    Ok(found.map(Json).ok_or(StatusCode::SERVICE_UNAVAILABLE))
}

impl Places {
    pub fn new(folder: PathBuf, source: Source) -> Self {
        let file = folder.join("places.db");
        let towns = Arc::new(Mutex::new(open(&file)));
        let source = Arc::new(source);
        Self {
            file,
            source,
            towns,
        }
    }

    /// Fetches the list when there is none, and once a month after. Never ends.
    pub async fn keep_fresh(self) {
        loop {
            let wait = match self.refresh().await {
                Ok(()) => LOOK_AGAIN,
                Err(why) => {
                    eprintln!("the list of places stays as it was: {why:#}");
                    TRY_AGAIN
                }
            };
            sleep(wait).await;
        }
    }

    pub async fn refresh(&self) -> Result<()> {
        let made =
            self.with(|towns| Ok(towns.query_row("SELECT made FROM list", [], |row| row.get(0))?));
        let made: Option<i64> = made.await?;
        if made.is_some_and(|made| now().is_ok_and(|now| now - made < FRESH)) {
            return Ok(());
        }
        let http = reqwest::Client::builder().timeout(PATIENCE).build()?;
        let fetch = async |name: &str| -> Result<Vec<u8>> {
            let page = format!("{}/{name}", self.source.site);
            let mut answer = http.get(page).send().await?.error_for_status()?;
            let mut file = Vec::new();
            while let Some(more) = answer.chunk().await? {
                file.extend_from_slice(&more);
                ensure!(
                    file.len() as u64 <= self.source.largest,
                    "{name} is too big"
                );
            }
            Ok(file)
        };
        let files = Files {
            towns: fetch("cities1000.zip").await?,
            regions: fetch("admin1CodesASCII.txt").await?,
            countries: fetch("countryInfo.txt").await?,
        };
        let places = self.clone();
        let many = spawn_blocking(move || places.replace(&files)).await??;
        println!("Astral has a new list of {many} places");
        Ok(())
    }

    // The old one stays until the new one is whole.
    fn replace(&self, files: &Files) -> Result<i64> {
        let new = self.file.with_extension("new");
        if new.exists() {
            std::fs::remove_file(&new)?;
        }
        let many = build(&new, files, self.source.largest)?;
        let mut towns = self.towns.lock().unwrap_or_else(PoisonError::into_inner);
        let before: i64 = match towns.as_ref() {
            Some(old) => old.query_row("SELECT count(*) FROM towns", [], |row| row.get(0))?,
            None => 0,
        };
        // Towns come and go a few at a time. A tenth of them gone is half a list.
        let fewest = self.source.fewest.max(before * 9 / 10);
        ensure!(many >= fewest, "the new list has only {many} places");
        *towns = None;
        let moved = std::fs::rename(&new, &self.file);
        *towns = open(&self.file);
        moved?;
        Ok(many)
    }

    /// None while there is no list yet.
    async fn called(&self, name: String) -> Result<Option<Vec<Found>>> {
        self.with(move |towns| {
            if name.chars().count() > LONGEST_NAME {
                return Ok(Vec::new());
            }
            let words: Vec<String> = name
                .to_lowercase()
                .replace(',', " , ")
                .split_whitespace()
                .map(str::to_string)
                .collect();
            // The longest name first, so New York isn't a New in York.
            for end in (1..=words.len()).rev() {
                let (name, inside) = words.split_at(end);
                let found = named(towns, &joined(name), &joined(inside))?;
                if !found.is_empty() {
                    return Ok(found);
                }
            }
            Ok(Vec::new())
        })
        .await
    }

    async fn near(&self, latitude: f64, longitude: f64) -> Result<Option<Vec<Found>>> {
        self.with(move |towns| {
            let mut near = Vec::new();
            // Most places have a town close by. The sea and the ice don't.
            for reach in [0.3, 1.5, 8.0] {
                near = around(towns, latitude, longitude, reach)?;
                if !near.is_empty() {
                    break;
                }
            }
            near.sort_by(|(one, _), (other, _)| one.total_cmp(other));
            near.truncate(MOST);
            Ok(near.into_iter().map(|(_, found)| found).collect())
        })
        .await
    }

    pub(crate) async fn numbered(&self, number: i64) -> Result<Option<Place>> {
        let place = self.with(move |towns| {
            let town = "SELECT * FROM towns WHERE number = ?1";
            Ok(towns.query_row(town, [number], place).optional()?)
        });
        Ok(place.await?.flatten())
    }

    async fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
    ) -> Result<Option<T>> {
        let towns = self.towns.clone();
        spawn_blocking(move || {
            let towns = towns.lock().unwrap_or_else(PoisonError::into_inner);
            towns.as_ref().map(work).transpose()
        })
        .await?
    }
}

fn open(file: &std::path::Path) -> Option<Connection> {
    Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()
}

fn joined(words: &[String]) -> String {
    let words: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|word| *word != ",")
        .collect();
    words.join(" ")
}

fn named(towns: &Connection, name: &str, inside: &str) -> Result<Vec<Found>> {
    let mut rows = towns.prepare_cached(
        "SELECT towns.* FROM names JOIN towns ON towns.number = names.town
         WHERE names.name = ?1 ORDER BY people DESC, number",
    )?;
    let mut rows = rows.query([name])?;
    let mut found: Vec<Found> = Vec::new();
    while let Some(row) = rows.next()? {
        let one = here(row)?;
        let twice = found.iter().any(|other| other.label == one.label);
        if !twice && is_inside(row, inside)? {
            found.push(one);
        }
        if found.len() == MOST {
            break;
        }
    }
    Ok(found)
}

/// Whether the rest of what was typed is where the town is: Paris Texas, Paris TX,
/// Paris TX USA.
fn is_inside(row: &Row, inside: &str) -> Result<bool> {
    let get = |column| -> rusqlite::Result<String> { row.get(column) };
    let region = [
        get("region")?.to_lowercase(),
        get("region_code")?.to_lowercase(),
    ];
    let code = get("country_code")?.to_lowercase();
    let mut country = vec![get("country")?.to_lowercase(), code.clone()];
    match code.as_str() {
        "us" => country.extend(["usa".to_string(), "america".to_string()]),
        "gb" => country.push("uk".to_string()),
        _ => {}
    }
    let both = |region: &String| {
        let mut country = country.iter();
        country.any(|country| inside == format!("{region} {country}"))
    };
    Ok(inside.is_empty()
        || country.iter().any(|country| country == inside)
        || region.iter().any(|region| region == inside || both(region)))
}

/// Towns with how far they are, for putting the nearest first.
fn around(
    towns: &Connection,
    latitude: f64,
    longitude: f64,
    reach: f64,
) -> Result<Vec<(f64, Found)>> {
    // A degree across gets shorter towards the poles.
    let across = latitude.to_radians().cos().max(0.02);
    let mut rows = towns.prepare_cached(
        "SELECT * FROM towns WHERE latitude BETWEEN ?1 AND ?2 AND NOT part_of_one",
    )?;
    let mut rows = rows.query(params![latitude - reach, latitude + reach])?;
    let mut near = Vec::new();
    while let Some(row) = rows.next()? {
        let up = row.get::<_, f64>("latitude")? - latitude;
        let side = (row.get::<_, f64>("longitude")? - longitude + 540.0).rem_euclid(360.0) - 180.0;
        let far = up.hypot(side * across);
        if far <= reach {
            near.push((far, here(row)?));
        }
    }
    Ok(near)
}

fn here(row: &Row) -> Result<Found> {
    Ok(Found {
        number: row.get("number")?,
        label: place(row)?.label(),
    })
}

fn place(row: &Row) -> rusqlite::Result<Place> {
    let region = match row.get("region_same")? {
        true => String::new(),
        false => row.get("region")?,
    };
    Ok(Place {
        name: row.get("name")?,
        region,
        country: row.get("country")?,
        timezone: row.get("timezone")?,
        latitude: row.get("latitude")?,
        longitude: row.get("longitude")?,
    })
}
