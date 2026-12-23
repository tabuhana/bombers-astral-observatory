use std::path::PathBuf;

use anyhow::{Result, bail};
use url::Url;

use crate::{Discord, Sites};

const BACK: &str = "/api/sign-in/back";

#[derive(Debug)]
pub struct Settings {
    pub port: u16,
    pub data: PathBuf,
    /// How everyone else reaches Astral.
    address: Url,
    discord_id: String,
    discord_secret: String,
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
                "ASTRAL_ADDRESS is {address}; it should look like https://bombers.example.com"
            ));
        }

        match (parsed_port, parsed_address) {
            (Some(port), Some(address)) if wrong.is_empty() => Ok(Self {
                port,
                data: data.into(),
                address,
                discord_id,
                discord_secret,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good(name: &str) -> Option<String> {
        let value = match name {
            "ASTRAL_PORT" => "4000",
            "ASTRAL_DATA" => "/home/astral/data",
            "ASTRAL_ADDRESS" => "https://bombers.example.com",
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
    }

    #[test]
    fn everything_wrong_is_said_at_once() {
        let wrong = Settings::read(|name| match name {
            "ASTRAL_PORT" => Some("many".to_string()),
            "ASTRAL_ADDRESS" => Some("http://bombers.example.com".to_string()),
            "DISCORD_SECRET" => Some(" ".to_string()),
            _ => good(name),
        })
        .unwrap_err()
        .to_string();

        assert_eq!(wrong.lines().count(), 4, "{wrong}");
        for name in ["ASTRAL_PORT", "ASTRAL_ADDRESS", "DISCORD_SECRET"] {
            assert!(wrong.contains(name), "{wrong}");
        }
    }
}
