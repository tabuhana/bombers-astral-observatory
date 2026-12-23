use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::{Client, RequestBuilder};
use serde::de::DeserializeOwned;
use shared::FRIENDS;
use url::Url;

use crate::local::{Answer, Ask};

const WAIT: Duration = Duration::from_secs(10);

/// Asks Astral for what the commands want. Only the part that stays on has one.
#[derive(Clone)]
pub struct Astral {
    http: Client,
    friends: Url,
    key: String,
}

impl Astral {
    pub fn new(address: &Url, key: &str) -> Result<Self> {
        Ok(Self {
            http: Client::builder().timeout(WAIT).build()?,
            friends: address.join(FRIENDS)?,
            key: key.to_string(),
        })
    }

    pub async fn answer(&self, ask: Ask) -> Result<Answer> {
        let friends = self.friends.clone();
        Ok(match ask {
            Ask::Who | Ask::Off => Answer::Off,
            Ask::Friends => Answer::Friends(self.send(self.http.get(friends)).await?),
            Ask::Change(change) => {
                Answer::Changed(self.send(self.http.post(friends).json(&change)).await?)
            }
        })
    }

    async fn send<T: DeserializeOwned>(&self, asked: RequestBuilder) -> Result<T> {
        let answer = asked.bearer_auth(&self.key).send().await;
        let answer = answer.context("Astral can't be reached")?;
        let answer = answer.error_for_status().context("Astral said no")?;
        answer.json().await.context("Astral said something odd")
    }
}
