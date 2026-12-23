use std::fmt::Write;
use std::sync::Arc;

use anyhow::{Result, bail};
use shared::{Edit, Found, LOCATION, Look, TIMEZONE, Thing};
use tokio::task::spawn_blocking;

use crate::Cup;
use crate::local::{Answer, Ask};
use crate::profile::settled;

const HERE: &str = "here";

impl Cup {
    /// Puts a real place on your profile, the one typed or where this computer is.
    pub(crate) async fn live(&self, typed: &str) -> Result<String> {
        let typed = typed.trim();
        let here = typed.eq_ignore_ascii_case(HERE);
        let look = if here {
            let ask = Arc::clone(&self.here);
            let Some((latitude, longitude)) = spawn_blocking(move || ask()).await? else {
                bail!(
                    "This computer doesn't say where it is. Turn location on in Windows \
                     Settings, under Privacy & security, or type a town instead."
                );
            };
            Look::Near {
                latitude,
                longitude,
            }
        } else {
            let name = typed.to_string();
            Look::Called { name }
        };
        let found = match self.through(Ask::Look(look)).await? {
            Answer::Found(Some(found)) => found,
            Answer::Found(None) => {
                bail!("Astral is still getting its list of places. Try again in a few minutes.")
            }
            other => bail!("cup answered something odd: {other:?}"),
        };
        let number = match &found[..] {
            [] if here => bail!("There's no town near this computer. Type one instead."),
            [] => bail!("No place called {typed}. Try the nearest town, or add its country."),
            // Where this computer is was blurred, so it's always worth a look.
            [only] if !here => only.number,
            _ => self.pick_place(&found).await?,
        };
        settled(self.edit(Edit::Live { number }).await?)?;
        let (Some(location), Some(timezone)) = (Thing::called(LOCATION), Thing::called(TIMEZONE))
        else {
            bail!("A profile has no location.");
        };
        let (location, timezone) = (self.look(location).await?, self.look(timezone).await?);
        Ok(format!(
            "{location}\n{timezone}\nWhoever runs Astral can see your town too."
        ))
    }

    async fn pick_place(&self, found: &[Found]) -> Result<i64> {
        let mut question = String::new();
        for (place, one) in found.iter().enumerate() {
            writeln!(question, "{}. {}", place + 1, one.label)?;
        }
        writeln!(question, "Towns from GeoNames (geonames.org), CC BY 4.0.")?;
        write!(question, "Which one? Press Enter for 1, or type no: ")?;
        let typed = self.question(question).await?;
        let picked = match typed.trim() {
            "" => Some(1),
            typed => typed.parse::<usize>().ok(),
        };
        let picked = picked.and_then(|place| found.get(place.checked_sub(1)?));
        match picked {
            Some(one) => Ok(one.number),
            None => bail!("Nothing changed."),
        }
    }
}
