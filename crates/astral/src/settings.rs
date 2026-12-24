use std::path::PathBuf;

use anyhow::{Result, bail};
use url::Url;

use crate::{Bucket, Discord, Sites};

const BACK: &str = "/sign-in/back";
const BUCKET: [&str; 3] = ["PICTURES_PLACE", "PICTURES_ID", "PICTURES_SECRET"];

pub struct Settings {
    pub port: u16,
    pub data: PathBuf,
    /// How everyone else reaches Astral.
    address: Url,
    discord_id: String,
    discord_secret: String,
    /// Its address with its name at the end, the key's id, and the key.
    bucket: Option<(Url, String, String)>,
}

impl Settings {
    /// Checked before anything starts, and everything wrong is said at once.
    pub fn read(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut wrong = Vec::new();
        let mut need = |name: &str| {
            get(name)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| {
                    wrong.push(format!("{name} is not set"));
                    String::new()
                })
        };
        let port = need("ASTRAL_PORT");
        let data = need("ASTRAL_DATA");
        let address = need("ASTRAL_ADDRESS");
        let discord_id = need("DISCORD_ID");
        let discord_secret = need("DISCORD_SECRET");

        let parsed_port = port.parse().ok().filter(|&port: &u16| port > 0);
        if parsed_port.is_none() && !port.is_empty() {
            wrong.push(format!("ASTRAL_PORT is {port}, which is not a port"));
        }
        let parsed_address = Url::parse(&address)
            .ok()
            .filter(|address| address.scheme() == "https" && address.path() == "/");
        if parsed_address.is_none() && !address.is_empty() {
            wrong.push(format!(
                "ASTRAL_ADDRESS is {address}; it should look like https://astral.example.com"
            ));
        }

        let bucket = BUCKET.map(|name| get(name).filter(|value| !value.trim().is_empty()));
        let bucket = match bucket {
            [None, None, None] => None,
            [Some(place), Some(id), Some(secret)] => {
                let parsed = Url::parse(&place)
                    .ok()
                    .filter(|place| place.scheme() == "https" && place.path().len() > 1);
                if parsed.is_none() {
                    wrong.push(format!(
                        "PICTURES_PLACE is {place}; it should be https, with the bucket at the end"
                    ));
                }
                parsed.map(|place| (place, id, secret))
            }
            some => {
                for (name, _) in BUCKET.iter().zip(&some).filter(|(_, set)| set.is_none()) {
                    wrong.push(format!("{name} is not set"));
                }
                None
            }
        };

        match (parsed_port, parsed_address) {
            (Some(port), Some(address)) if wrong.is_empty() => Ok(Self {
                port,
                data: data.into(),
                address,
                discord_id,
                discord_secret,
                bucket,
            }),
            _ => bail!("Astral can't start:\n  {}", wrong.join("\n  ")),
        }
    }

    pub fn discord(&self) -> Result<Discord> {
        Discord::new(
            self.discord_id.clone(),
            self.discord_secret.clone(),
            self.address.join(BACK)?.to_string(),
            Sites::default(),
        )
    }

    /// Where pictures are kept, once there is one.
    pub fn bucket(&self) -> Result<Option<Bucket>> {
        let bucket = self.bucket.clone();
        bucket
            .map(|(place, id, secret)| Bucket::new(place, id, secret))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good(name: &str) -> Option<String> {
        let value = match name {
            "ASTRAL_PORT" => "4000",
            "ASTRAL_DATA" => "/home/astral/data",
            "ASTRAL_ADDRESS" => "https://astral.example.com",
            "DISCORD_ID" => "1",
            "DISCORD_SECRET" => "s",
            _ => return None,
        };
        Some(value.to_string())
    }

    #[test]
    fn good_settings_are_read() {
        let settings = Settings::read(good).unwrap();

        assert_eq!(settings.port, 4000);
        assert_eq!(settings.data, PathBuf::from("/home/astral/data"));
        assert!(settings.bucket().unwrap().is_none());
    }

    #[test]
    fn a_bucket_is_all_there_or_not_at_all() {
        let with = |place: Option<&str>, secret: Option<&str>| {
            Settings::read(|name| match name {
                "PICTURES_PLACE" => place.map(str::to_string),
                "PICTURES_ID" => Some("1".to_string()),
                "PICTURES_SECRET" => secret.map(str::to_string),
                _ => good(name),
            })
        };
        let place = Some("https://bucket.example.com/pictures");

        let settings = with(place, Some("s")).unwrap();
        assert!(settings.bucket().unwrap().is_some());
        for (place, secret, wrong) in [
            (None, Some("s"), "PICTURES_PLACE"),
            (place, Some(" "), "PICTURES_SECRET"),
            (
                Some("https://bucket.example.com"),
                Some("s"),
                "PICTURES_PLACE",
            ),
            (
                Some("http://bucket.example.com/pictures"),
                Some("s"),
                "PICTURES_PLACE",
            ),
        ] {
            let said = with(place, secret).err().unwrap().to_string();
            assert_eq!(said.lines().count(), 2, "{said}");
            assert!(said.contains(wrong), "{said}");
        }
    }

    #[test]
    fn everything_wrong_is_said_at_once() {
        let wrong = Settings::read(|name| match name {
            "ASTRAL_PORT" => Some("many".to_string()),
            "ASTRAL_ADDRESS" => Some("http://astral.example.com".to_string()),
            "DISCORD_SECRET" => Some(" ".to_string()),
            _ => good(name),
        })
        .err()
        .unwrap()
        .to_string();

        assert_eq!(wrong.lines().count(), 4, "{wrong}");
        for name in ["ASTRAL_PORT", "ASTRAL_ADDRESS", "DISCORD_SECRET"] {
            assert!(wrong.contains(name), "{wrong}");
        }
    }
}
