use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::{Client, Response};
use serde::Deserialize;
use url::Url;

const WAIT: Duration = Duration::from_secs(10);

/// Where Discord is.
#[derive(Clone)]
pub struct Sites {
    pub page: String,
    pub api: String,
}

impl Default for Sites {
    fn default() -> Self {
        Self {
            page: "https://discord.com/oauth2/authorize".to_string(),
            api: "https://discord.com/api/v10".to_string(),
        }
    }
}

/// Asks Discord who someone is, and nothing else.
pub struct Discord {
    id: String,
    secret: String,
    back: String,
    sites: Sites,
    http: Client,
}

pub struct Account {
    pub id: String,
    pub name: String,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
}

#[derive(Deserialize)]
struct User {
    id: String,
    username: String,
    global_name: Option<String>,
}

impl Discord {
    /// `back` has to be the same, letter for letter, as what Discord has for Astral.
    pub fn new(id: String, secret: String, back: String, sites: Sites) -> Result<Self> {
        Ok(Self {
            id,
            secret,
            back,
            sites,
            http: Client::builder().timeout(WAIT).build()?,
        })
    }

    /// The same one, for sign-ins that end somewhere else.
    pub fn coming_back_to(&self, back: String) -> Self {
        Self {
            id: self.id.clone(),
            secret: self.secret.clone(),
            back,
            sites: self.sites.clone(),
            http: self.http.clone(),
        }
    }

    /// Where someone says yes. Discord hands `state` back untouched.
    pub fn page(&self, state: &str) -> Result<Url> {
        let asked = [
            ("client_id", self.id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", &self.back),
            ("scope", "identify"),
            ("state", state),
        ];
        Ok(Url::parse_with_params(&self.sites.page, asked)?)
    }

    pub async fn who(&self, code: &str) -> Result<Account> {
        let token = self.token(code).await?;
        let user = self.user(&token).await;
        // Handed back at once, so nothing here can open anyone's Discord.
        if let Err(error) = self.give_back(&token).await {
            eprintln!("Discord didn't take its token back: {error:#}");
        }
        let user = user?;
        Ok(Account {
            id: user.id,
            name: user
                .global_name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(user.username),
        })
    }

    async fn token(&self, code: &str) -> Result<String> {
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &self.back),
        ];
        let answer = self.post("/oauth2/token", &form).await?;
        let token: Token = answer.json().await.context("reading Discord's token")?;
        Ok(token.access_token)
    }

    async fn user(&self, token: &str) -> Result<User> {
        let asked = self.http.get(format!("{}/users/@me", self.sites.api));
        let answer = asked.bearer_auth(token).send().await?.error_for_status()?;
        answer.json().await.context("reading Discord's account")
    }

    async fn give_back(&self, token: &str) -> Result<()> {
        self.post("/oauth2/token/revoke", &[("token", token)])
            .await?;
        Ok(())
    }

    async fn post(&self, path: &str, form: &[(&str, &str)]) -> Result<Response> {
        let asked = self.http.post(format!("{}{path}", self.sites.api));
        let signed = asked.basic_auth(&self.id, Some(&self.secret));
        Ok(signed.form(form).send().await?.error_for_status()?)
    }
}
