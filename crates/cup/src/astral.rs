use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::{Client, RequestBuilder, Response};
use serde::de::DeserializeOwned;
use shared::{FRIENDS, STATUS};
use url::Url;

use crate::local::{Answer, Ask};

const WAIT: Duration = Duration::from_secs(10);

/// Asks Astral for what the commands want. Only the part that stays on has one.
#[derive(Clone)]
pub struct Astral {
    http: Client,
    friends: Url,
    status: Url,
    key: String,
}

impl Astral {
    pub fn new(address: &Url, key: &str) -> Result<Self> {
        Ok(Self {
            http: Client::builder().timeout(WAIT).build()?,
            friends: address.join(FRIENDS)?,
            status: address.join(STATUS)?,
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
            Ask::Status(status) => {
                self.ask(self.http.post(self.status.clone()).json(&status))
                    .await?;
                Answer::Status(status)
            }
        })
    }

    async fn ask(&self, asked: RequestBuilder) -> Result<Response> {
        let answer = asked.bearer_auth(&self.key).send().await;
        let answer = answer.context("Astral can't be reached")?;
        answer.error_for_status().context("Astral said no")
    }

    async fn send<T: DeserializeOwned>(&self, asked: RequestBuilder) -> Result<T> {
        let answer = self.ask(asked).await?;
        answer.json().await.context("Astral said something odd")
    }
}
