use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use shared::{
    ADMIN, DEVICES, FRIENDS, LARGEST_PICTURE, LetIn, MESSAGE_FILES, MESSAGE_PICTURES, PHONE_CODE,
    PHONE_DIGITS, PICTURES, PLACES, PROFILE, SPACE, STATUS, THEMES, Theme, Uploaded, WALLPAPERS,
};
use tokio::fs;
use url::Url;

use crate::local::{Answer, Ask};
use crate::save::save;

const WAIT: Duration = Duration::from_secs(10);
pub const WAIT_FOR_PICTURE: Duration = Duration::from_secs(2 * 60);
pub const WAIT_FOR_FILE: Duration = Duration::from_secs(10 * 60);

/// Asks Astral for what the commands want. Only the part that stays on has one.
#[derive(Clone)]
pub struct Astral {
    pub http: Client,
    address: Url,
    friends: Url,
    status: Url,
    profile: Url,
    places: Url,
    pictures: Url,
    message_pictures: Url,
    message_files: Url,
    space: Url,
    admin: Url,
    key: String,
}

impl Astral {
    pub fn new(address: &Url, key: &str) -> Result<Self> {
        Ok(Self {
            http: Client::builder().timeout(WAIT).build()?,
            address: address.clone(),
            friends: address.join(FRIENDS)?,
            status: address.join(STATUS)?,
            profile: address.join(PROFILE)?,
            places: address.join(PLACES)?,
            pictures: address.join(PICTURES)?,
            message_pictures: address.join(MESSAGE_PICTURES)?,
            message_files: address.join(MESSAGE_FILES)?,
            space: address.join(SPACE)?,
            admin: address.join(ADMIN)?,
            key: key.to_string(),
        })
    }

    pub fn at(&self, path: &str) -> Result<Url> {
        Ok(self.address.join(path)?)
    }

    pub async fn answer(&self, ask: Ask) -> Result<Answer> {
        let friends = self.friends.clone();
        let profile = self.profile.clone();
        Ok(match ask {
            Ask::Who
            | Ask::On
            | Ask::LetGo
            | Ask::Off
            | Ask::Play
            | Ask::Calls
            | Ask::Watch
            | Ask::Chat(_)
            | Ask::ReadChat(_)
            | Ask::Direct(_) => Answer::Off,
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
                self.fetch(&self.message_files, &[&friend, &version], &to)
                    .await?,
            ),
            Ask::SaveFromChat {
                friend,
                version,
                name,
                folder,
            } => {
                let from = under(self.message_files.clone(), &[&friend, &version]);
                let bytes = self.bytes(from, WAIT_FOR_FILE).await?;
                Answer::Saved(match bytes {
                    Some(bytes) => Some(save(&folder, &name, &bytes)?),
                    None => None,
                })
            }
            Ask::Devices => Answer::Devices(self.send(self.http.get(self.at(DEVICES)?)).await?),
            Ask::SignOutDevice(id) => {
                let out = self.http.delete(under(self.at(DEVICES)?, &[&id]));
                Answer::SignedOut(self.send(out).await?)
            }
            Ask::PhoneCode => {
                let code = self.http.post(self.at(PHONE_CODE)?);
                Answer::PhoneCode(self.unless(StatusCode::SERVICE_UNAVAILABLE, code).await?)
            }
            Ask::HidePhoneCode => {
                self.ask(self.http.delete(self.at(PHONE_CODE)?)).await?;
                Answer::Phone(LetIn::Over)
            }
            Ask::PhoneDigits(digits) => {
                let digits = self.http.post(self.at(PHONE_DIGITS)?).json(&digits);
                Answer::Phone(self.send(digits).await?)
            }
            Ask::ReadTheme(key) => Answer::Theme(self.theme(&key).await?),
            Ask::FetchWallpaper { mark, to } => {
                Answer::Seen(self.fetch(&self.at(WALLPAPERS)?, &[&mark], &to).await?)
            }
            Ask::ChangeTheme(change) => Answer::ThemeChanged(self.change_theme(change).await?),
            Ask::NextNote { folder } => Answer::Note(self.next_note(&folder).await?),
            Ask::GotNote(id) => Answer::Got(self.got_note(&id).await?),
        })
    }

    async fn theme(&self, key: &str) -> Result<Option<Theme>> {
        let theme = self.http.get(under(self.at(THEMES)?, &[key]));
        self.unless(StatusCode::NOT_FOUND, theme).await
    }

    /// Gives Astral a picture or a file for a message. An error is only that it can't be
    /// reached.
    pub async fn upload(&self, file: &Path, name: &str) -> Result<Uploaded> {
        let wrong = |why: &str| {
            let why = why.to_string();
            Ok(Uploaded::Wrong { why })
        };
        let Ok(bytes) = fs::read(file).await else {
            return wrong("The file can't be read.");
        };
        let picture = looks_like_a_picture(name) && bytes.len() as u64 <= LARGEST_PICTURE;
        let (to, wait) = match picture {
            true => (&self.message_pictures, WAIT_FOR_PICTURE),
            false => (&self.message_files, WAIT_FOR_FILE),
        };
        let put = self.http.put(to.clone()).body(bytes).timeout(wait);
        match self.reach(put).await {
            Ok(answer) if answer.status().is_success() => Ok(answer.json().await?),
            Ok(_) => wrong("Astral can't take files right now. Try again later."),
            Err(error) if error.downcast_ref().is_some_and(reqwest::Error::is_timeout) => {
                wrong("The file took too long to send. Try again later.")
            }
            Err(error) => Err(error),
        }
    }

    /// False when it isn't there, or not now.
    async fn fetch(&self, from: &Url, picture: &[&str], to: &Path) -> Result<bool> {
        let from = under(from.clone(), picture);
        let Some(bytes) = self.bytes(from, WAIT_FOR_PICTURE).await? else {
            return Ok(false);
        };
        fs::write(to, bytes).await?;
        Ok(true)
    }

    async fn bytes(&self, from: Url, wait: Duration) -> Result<Option<Vec<u8>>> {
        let answer = self.reach(self.http.get(from).timeout(wait)).await?;
        if !answer.status().is_success() {
            return Ok(None);
        }
        let bytes = answer.bytes().await.context("Astral can't be reached")?;
        Ok(Some(bytes.into()))
    }

    /// None when Astral answers with `not`.
    pub async fn unless<T: DeserializeOwned>(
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

    pub async fn reach(&self, asked: RequestBuilder) -> Result<Response> {
        let answer = asked.bearer_auth(&self.key).send().await;
        answer.context("Astral can't be reached")
    }

    async fn ask(&self, asked: RequestBuilder) -> Result<Response> {
        self.reach(asked)
            .await?
            .error_for_status()
            .context("Astral said no")
    }

    pub async fn send<T: DeserializeOwned>(&self, asked: RequestBuilder) -> Result<T> {
        let answer = self.ask(asked).await?;
        answer.json().await.context("Astral said something odd")
    }
}

/// Only by its name. Astral looks at what's in it.
fn looks_like_a_picture(name: &str) -> bool {
    let end = Path::new(name).extension().and_then(|end| end.to_str());
    end.is_some_and(|end| {
        ["png", "jpg", "jpeg", "gif", "webp"].contains(&end.to_lowercase().as_str())
    })
}

pub fn under(mut address: Url, parts: &[&str]) -> Url {
    if let Ok(mut path) = address.path_segments_mut() {
        path.extend(parts);
    }
    address
}
