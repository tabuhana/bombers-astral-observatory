use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use zip::ZipArchive;

use crate::store::now;

/// GeoNames' files as they come. https://download.geonames.org/export/dump/readme.txt
/// says what is in each column.
pub struct Files {
    pub towns: Vec<u8>,
    pub regions: Vec<u8>,
    pub countries: Vec<u8>,
}

/// Makes the list Astral looks in. Says how many towns it has. `largest` is how much
/// may come out of the zip.
pub fn build(file: &Path, files: &Files, largest: u64) -> Result<i64> {
    let regions = second_by_first(&files.regions, 1)?;
    let countries = second_by_first(&files.countries, 4)?;
    let mut db = Connection::open(file)?;
    // It is only used once it's whole, so there is nothing to protect on the way.
    db.pragma_update(None, "journal_mode", "off")?;
    db.pragma_update(None, "synchronous", "off")?;
    let turn = db.transaction()?;
    turn.execute_batch(include_str!("schema/places.sql"))?;

    let mut zip = ZipArchive::new(Cursor::new(&files.towns))?;
    // One past the most, to tell a list that just fits from one that was cut off.
    let towns = zip.by_name("cities1000.txt")?.take(largest + 1);
    let mut towns = BufReader::new(towns);
    let (mut many, mut whole) = (0, 0);
    let mut line = String::new();
    while towns.read_line(&mut line)? > 0 {
        ensure!(towns.get_ref().limit() > 0, "the list is too big");
        let town = std::mem::take(&mut line);
        let part: Vec<&str> = town.trim_end().split('\t').collect();
        let [
            number,
            name,
            plain,
            others,
            latitude,
            longitude,
            _,
            kind,
            country,
            _,
            region,
            ..,
        ] = part[..]
        else {
            continue;
        };
        let (Some(people), Some(timezone)) = (part.get(14), part.get(17)) else {
            continue;
        };
        let number: i64 = number.parse().context("a town without a number")?;
        let whole_region = regions.get(format!("{country}.{region}").as_str());
        let whole_country = countries.get(country);
        if whole_region.is_some() && whole_country.is_some() {
            whole += 1;
        }
        turn.prepare_cached(
            "INSERT INTO towns VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )?
        .execute(params![
            number,
            name,
            whole_region.unwrap_or(&""),
            region,
            whole_region.is_some_and(|region| [name, plain].contains(region)),
            whole_country.unwrap_or(&country),
            country,
            timezone,
            latitude.parse::<f64>()?,
            longitude.parse::<f64>()?,
            people.parse::<i64>().unwrap_or(0),
            // A part of a city has its own row, which is no help in finding the city.
            kind == "PPLX",
        ])?;
        let names: BTreeSet<String> = [name, plain]
            .into_iter()
            .chain(others.split(','))
            .map(|name| name.replace(',', " ").to_lowercase())
            .filter(|name| !name.is_empty())
            .collect();
        let mut add = turn.prepare_cached("INSERT INTO names (name, town) VALUES (?1, ?2)")?;
        for name in names {
            add.execute(params![name, number])?;
        }
        many += 1;
    }
    // A few towns have no region. When most don't, the other two files are broken.
    ensure!(whole * 2 > many, "most towns have no region or country");
    turn.execute("INSERT INTO list (made) VALUES (?1)", [now()?])?;
    turn.commit()?;
    Ok(many)
}

fn second_by_first(file: &[u8], second: usize) -> Result<HashMap<&str, &str>> {
    let lines = std::str::from_utf8(file)?.lines();
    let lines = lines.filter(|line| !line.starts_with('#'));
    Ok(lines
        .filter_map(|line| {
            let first = line.split('\t').next()?;
            Some((first, line.split('\t').nth(second)?))
        })
        .collect())
}
