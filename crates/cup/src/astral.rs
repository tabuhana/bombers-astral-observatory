use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use shared::{
    ADMIN, FRIENDS, MESSAGE_PICTURES, PICTURES, PLACES, PROFILE, SPACE, STATUS, Uploaded,
};
use tokio::fs;
use url::Url;

use crate::local::{Answer, Ask};

const WAIT: Duration = Duration::from_secs(10);
const WAIT_FOR_PICTURE: Duration = Duration::from_secs(2 * 60);

/// Asks Astral for what the commands want. Only the part that stays on has one.
#[derive(Clone)]
pub struct Astral {
    http: Client,
    friends: Url,
    status: Url,
    profile: Url,
    places: Url,
    pictures: Url,
    in_messages: Url,
    space: Url,
    admin: Url,
    key: String,
}

impl Astral {
    pub fn new(address: &Url, key: &str) -> Result<Self> {
        Ok(Self {
            http: Client::builder().timeout(WAIT).build()?,
            friends: address.join(FRIENDS)?,
            status: address.join(STATUS)?,
            profile: address.join(PROFILE)?,
            places: address.join(PLACES)?,
            pictures: address.join(PICTURES)?,
            in_messages: address.join(MESSAGE_PICTURES)?,
            space: address.join(SPACE)?,
            admin: address.join(ADMIN)?,
            key: key.to_string(),
        })
    }

    pub async fn answer(&self, ask: Ask) -> Result<Answer> {
        let friends = self.friends.clone();
        let profile = self.profile.clone();
        Ok(match ask {
            Ask::Who | Ask::Off | Ask::Play | Ask::Watch | Ask::Chat(_) | Ask::ReadChat(_) => {
                Answer::Off
            }
            Ask::Friends => Answer::Friends(self.send(self.http.get(friends)).await?),
            Ask::Change(change) => {
                Answer::Changed(self.send(self.http.post(friends).json(&change)).await?)
            }
            Ask::Status(status) => {
                self.ask(self.http.post(self.status.clone()).json(&status))
                    .await?;
                Answer::Status(status)
            }
            Ask::Mine => Answer::Mine(self.send(self.http.get(profile)).await?),
            Ask::View(friend) => {
                let theirs = self.http.get(under(profile, &[&friend]));
                Answer::Theirs(self.unless(StatusCode::NOT_FOUND, theirs).await?)
            }
            Ask::Look(look) => {
                let look = self.http.post(self.places.clone()).json(&look);
                Answer::Found(self.unless(StatusCode::SERVICE_UNAVAILABLE, look).await?)
            }
            Ask::Edit(edit) => {
                Answer::Edited(self.send(self.http.post(profile).json(&edit)).await?)
            }
            Ask::Space => Answer::Space(self.send(self.http.get(self.space.clone())).await?),
            Ask::Everyone => {
                let everyone = self.http.get(self.admin.clone());
                Answer::Everyone(self.unless(StatusCode::FORBIDDEN, everyone).await?)
            }
            Ask::Decide(decide) => {
                let decide = self.http.post(self.admin.clone()).json(&decide);
                Answer::Decided(self.unless(StatusCode::FORBIDDEN, decide).await?)
            }
            Ask::Picture { what, file } => {
                let bytes = fs::read(&file).await;
                let bytes = bytes.with_context(|| format!("can't read {}", file.display()))?;
                let picture = self
                    .http
                    .put(under(self.pictures.clone(), &[&what]))
                    .timeout(WAIT_FOR_PICTURE)
                    .body(bytes);
                Answer::Picture(
                    self.unless(StatusCode::SERVICE_UNAVAILABLE, picture)
                        .await?,
                )
            }
            Ask::See {
                friend,
                version,
                to,
            } => Answer::Seen(
                self.fetch(&self.pictures, &[&friend, &version], &to)
                    .await?,
            ),
            Ask::SeeInChat {
                friend,
                version,
                to,
            } => Answer::Seen(
                self.fetch(&self.in_messages, &[&friend, &version], &to)
                    .await?,
            ),
        })
    }

    /// Gives Astral a picture for a message. An error is only that it can't be reached.
    pub async fn upload(&self, file: &Path) -> Result<Uploaded> {
        let wrong = |why: &str| {
            let why = why.to_string();
            Ok(Uploaded::Wrong { why })
        };
        let Ok(bytes) = fs::read(file).await else {
            return wrong("The picture can't be read.");
        };
        let picture = self.http.put(self.in_messages.clone()).body(bytes);
        match self.reach(picture.timeout(WAIT_FOR_PICTURE)).await {
            Ok(answer) if answer.status().is_success() => Ok(answer.json().await?),
            Ok(_) => wrong("Astral can't take pictures right now. Try again later."),
            Err(error) if error.downcast_ref().is_some_and(reqwest::Error::is_timeout) => {
                wrong("The picture took too long to send. Try again later.")
            }
            Err(error) => Err(error),
        }
    }

    /// False when it isn't there, or not now.
    async fn fetch(&self, from: &Url, picture: &[&str], to: &Path) -> Result<bool> {
        let picture = self.http.get(under(from.clone(), picture));
        let answer = self.reach(picture.timeout(WAIT_FOR_PICTURE)).await?;
        if !answer.status().is_success() {
            return Ok(false);
        }
        let bytes = answer.bytes().await.context("Astral can't be reached")?;
        fs::write(to, bytes).await?;
        Ok(true)
    }

    /// None when Astral answers with `not`.
    async fn unless<T: DeserializeOwned>(
        &self,
        not: StatusCode,
        asked: RequestBuilder,
    ) -> Result<Option<T>> {
        let answer = self.reach(asked).await?;
        if answer.status() == not {
            return Ok(None);
        }
        let answer = answer.error_for_status().context("Astral said no")?;
        Ok(Some(
            answer.json().await.context("Astral said something odd")?,
        ))
    }

    async fn reach(&self, asked: RequestBuilder) -> Result<Response> {
        let answer = asked.bearer_auth(&self.key).send().await;
        answer.context("Astral can't be reached")
    }

    async fn ask(&self, asked: RequestBuilder) -> Result<Response> {
        self.reach(asked)
            .await?
            .error_for_status()
            .context("Astral said no")
    }

    async fn send<T: DeserializeOwned>(&self, asked: RequestBuilder) -> Result<T> {
        let answer = self.ask(asked).await?;
        answer.json().await.context("Astral said something odd")
    }
}

fn under(mut address: Url, parts: &[&str]) -> Url {
    if let Ok(mut path) = address.path_segments_mut() {
        path.extend(parts);
    }
    address
}
