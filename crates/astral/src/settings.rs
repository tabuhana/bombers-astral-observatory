use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use bucket::Bucket;
use url::Url;

use crate::{Discord, Seal, Site, Sites};

const BACK: &str = "/sign-in/back";
const PICTURES: [&str; 3] = ["PICTURES_PLACE", "PICTURES_ID", "PICTURES_SECRET"];
const LIBRARY: [&str; 3] = ["LIBRARY_PLACE", "LIBRARY_ID", "LIBRARY_SECRET"];

/// Its address with its name at the end, the key's id, and the key.
type Kept = (Url, String, String);

pub struct Settings {
    pub port: u16,
    pub data: PathBuf,
    /// Where it says which address a `cup` is seen from. Everybody has to reach that one
    /// over UDP.
    pub finder: Option<u16>,
    /// How everyone else reaches Astral.
    pub address: Url,
    /// Where the website is, once there is one.
    site: Option<Url>,
    discord_id: String,
    discord_secret: String,
    pictures: Option<Kept>,
    library: Option<Kept>,
    messages: Option<Arc<Seal>>,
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
        let finder = get("ASTRAL_FINDER").filter(|port| !port.trim().is_empty());
        let parsed_finder = finder.as_ref().and_then(|port| port.parse().ok());
        if let (Some(port), None | Some(0)) = (&finder, parsed_finder) {
            wrong.push(format!("ASTRAL_FINDER is {port}, which is not a port"));
        }
        let parsed_address = https(&address);
        if parsed_address.is_none() && !address.is_empty() {
            wrong.push(format!(
                "ASTRAL_ADDRESS is {address}; it should look like https://astral.example.com"
            ));
        }

        let site = get("SITE_ADDRESS").filter(|site| !site.trim().is_empty());
        let parsed_site = site.as_ref().and_then(|site| https(site));
        if let (Some(site), None) = (&site, &parsed_site) {
            wrong.push(format!(
                "SITE_ADDRESS is {site}; it should look like https://bombers.example.com"
            ));
        }

        let pictures = kept(PICTURES, &get, &mut wrong);
        let library = kept(LIBRARY, &get, &mut wrong);
        let messages = match get("MESSAGES_KEY").map(|key| Seal::new(&key)) {
            Some(Ok(seal)) => Some(Arc::new(seal)),
            Some(Err(why)) => {
                wrong.push(format!("MESSAGES_KEY: {why}"));
                None
            }
            None => None,
        };

        match (parsed_port, parsed_address) {
            (Some(port), Some(address)) if wrong.is_empty() => Ok(Self {
                port,
                data: data.into(),
                finder: parsed_finder,
                address,
                site: parsed_site,
                discord_id,
                discord_secret,
                pictures,
                library,
                messages,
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

    pub fn site(&self) -> Result<Option<Site>> {
        let discord = self.discord()?;
        let site = self.site.as_ref();
        site.map(|site| Site::new(site, &discord)).transpose()
    }

    /// What messages are encrypted with, once there is a key.
    pub fn messages(&self) -> Option<Arc<Seal>> {
        self.messages.clone()
    }

    /// Where pictures are kept, once there is one.
    pub fn pictures(&self) -> Result<Option<Bucket>> {
        open(&self.pictures)
    }

    /// Where the library is, once there is one.
    pub fn library(&self) -> Result<Option<Bucket>> {
        open(&self.library)
    }
}

fn https(address: &str) -> Option<Url> {
    let address = Url::parse(address).ok()?;
    (address.scheme() == "https" && address.path() == "/").then_some(address)
}

/// Only the pictures, for a command that needs none of the rest.
pub fn pictures_bucket(get: impl Fn(&str) -> Option<String>) -> Result<Option<Bucket>> {
    let mut wrong = Vec::new();
    let pictures = kept(PICTURES, get, &mut wrong);
    if !wrong.is_empty() {
        bail!(wrong.join("\n"));
    }
    open(&pictures)
}

fn open(kept: &Option<Kept>) -> Result<Option<Bucket>> {
    let bucket = kept.clone();
    bucket
        .map(|(place, id, secret)| Bucket::new(place, id, secret))
        .transpose()
}

/// All three of a bucket's settings, or none of them.
fn kept(
    names: [&str; 3],
    get: impl Fn(&str) -> Option<String>,
    wrong: &mut Vec<String>,
) -> Option<Kept> {
    match names.map(|name| get(name).filter(|value| !value.trim().is_empty())) {
        [None, None, None] => None,
        [Some(place), Some(id), Some(secret)] => {
            let parsed = Url::parse(&place)
                .ok()
                .filter(|place| place.scheme() == "https" && place.path().len() > 1);
            if parsed.is_none() {
                wrong.push(format!(
                    "{} is {place}; it should be https, with the bucket at the end",
                    names[0]
                ));
            }
            parsed.map(|place| (place, id, secret))
        }
        some => {
            for (name, _) in names.iter().zip(&some).filter(|(_, set)| set.is_none()) {
                wrong.push(format!("{name} is not set"));
            }
            None
        }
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

        assert_eq!((settings.port, settings.finder), (4000, None));
        assert_eq!(settings.data, PathBuf::from("/home/astral/data"));
        assert!(settings.pictures().unwrap().is_none());
        assert!(settings.library().unwrap().is_none());
        assert!(settings.site().unwrap().is_none());
    }

    #[test]
    fn a_website_is_told_by_its_own_address() {
        let with = |site: &str| {
            Settings::read(|name| match name {
                "SITE_ADDRESS" => Some(site.to_string()),
                _ => good(name),
            })
        };
        let site = with("https://bombers.example.com").unwrap().site();
        assert_eq!(site.unwrap().unwrap().origin, "https://bombers.example.com");
        let said = with("bombers.example.com").err().unwrap().to_string();
        assert!(said.contains("SITE_ADDRESS"), "{said}");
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
        assert!(settings.pictures().unwrap().is_some());
        assert!(settings.library().unwrap().is_none());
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
            "ASTRAL_FINDER" => Some("0".to_string()),
            "DISCORD_SECRET" => Some(" ".to_string()),
            _ => good(name),
        })
        .err()
        .unwrap()
        .to_string();

        assert_eq!(wrong.lines().count(), 5, "{wrong}");
        for name in [
            "ASTRAL_PORT",
            "ASTRAL_FINDER",
            "ASTRAL_ADDRESS",
            "DISCORD_SECRET",
        ] {
            assert!(wrong.contains(name), "{wrong}");
        }
    }
}
