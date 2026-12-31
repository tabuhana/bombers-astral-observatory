//! Hands out what is the same for everybody. It asks nobody who they are, and can only
//! read the library: putting something in it is done from the user's PC.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, LOCATION};
use axum::response::{IntoResponse, Response};
use bucket::Bucket;
use shared::{FILES, LARGEST_LIST, LIST, OFFER, Offer, good_file};
use tokio::sync::Mutex;

use crate::app::{Astral, NOTHING_HERE};

// Time to begin fetching. One that has begun can take as long as it needs.
const LINK: Duration = Duration::from_secs(5 * 60);

pub struct Library {
    pub bucket: Option<Bucket>,
    list: Newest,
    offer: Newest,
}

/// The last that was read of one small file in it.
struct Newest {
    file: &'static str,
    last: Mutex<Option<(Instant, String)>>,
}

impl Library {
    pub fn new(bucket: Option<Bucket>) -> Self {
        Self {
            bucket,
            list: Newest::of(LIST),
            offer: Newest::of(OFFER),
        }
    }
}

impl Newest {
    fn of(file: &'static str) -> Self {
        let last = Mutex::default();
        Self { file, last }
    }

    /// None when it isn't there.
    async fn read(&self, bucket: &Bucket, fresh: Duration) -> Result<Option<String>> {
        // Whoever comes while it's being fetched waits for that one.
        let mut last = self.last.lock().await;
        if let Some((when, text)) = &*last
            && when.elapsed() < fresh
        {
            return Ok(Some(text.clone()));
        }
        match read(bucket, self.file).await {
            Ok(Some(text)) => {
                *last = Some((Instant::now(), text.clone()));
                Ok(Some(text))
            }
            Ok(None) => {
                *last = None;
                Ok(None)
            }
            Err(why) => match &*last {
                // An older one is still a good one.
                Some((_, text)) => {
                    eprintln!("problem: {why:#}");
                    Ok(Some(text.clone()))
                }
                None => Err(why),
            },
        }
    }
}

async fn read(bucket: &Bucket, file: &str) -> Result<Option<String>> {
    let Some(mut found) = bucket.get(file).await? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    while let Some(more) = found.chunk().await? {
        bytes.extend_from_slice(&more);
        if bytes.len() > LARGEST_LIST {
            bail!("{file} in the library is too big");
        }
    }
    let text =
        String::from_utf8(bytes).with_context(|| format!("{file} in the library isn't text"))?;
    Ok(Some(text))
}

pub async fn list(State(astral): State<Arc<Astral>>) -> Response {
    let Some(bucket) = &astral.library.bucket else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match astral.library.list.read(bucket, astral.pace.list).await {
        Ok(Some(text)) => {
            let headers = [
                (CONTENT_TYPE, "application/json"),
                (CACHE_CONTROL, "no-store"),
            ];
            (headers, text).into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(why) => trouble(&why),
    }
}

/// A file never passes through here: whoever asks is sent to the bucket, with a link
/// that works for a few minutes.
pub async fn file(State(astral): State<Arc<Astral>>, Path(file): Path<String>) -> Response {
    let Some(bucket) = &astral.library.bucket else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    if !good_file(&file) {
        return StatusCode::NOT_FOUND.into_response();
    }
    send_on(bucket, &format!("{FILES}/{file}"))
}

/// The Bombers that somebody with the old one goes over to.
pub async fn offer(State(astral): State<Arc<Astral>>) -> Response {
    let (Some(bucket), Some(address)) = (&astral.library.bucket, &astral.address) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match offered(&astral, bucket).await {
        Ok(Some(offer)) => {
            let address = address.as_str().trim_end_matches('/');
            ([(CACHE_CONTROL, "no-store")], Json(offer.offered(address))).into_response()
        }
        Ok(None) => NOTHING_HERE.into_response(),
        Err(why) => trouble(&why),
    }
}

/// The program itself, under the name it was signed with.
pub async fn offered_file(State(astral): State<Arc<Astral>>, Path(name): Path<String>) -> Response {
    let Some(bucket) = &astral.library.bucket else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match offered(&astral, bucket).await {
        Ok(Some(offer)) if offer.name() == name => send_on(bucket, &offer.place()),
        Ok(_) => NOTHING_HERE.into_response(),
        Err(why) => trouble(&why),
    }
}

async fn offered(astral: &Astral, bucket: &Bucket) -> Result<Option<Offer>> {
    let text = astral.library.offer.read(bucket, astral.pace.list).await?;
    let offer = text.map(|text| serde_json::from_str(&text));
    offer
        .transpose()
        .context("what is there for the old Bombers can't be read")
}

fn send_on(bucket: &Bucket, file: &str) -> Response {
    match bucket.link(file, LINK) {
        Ok(link) => {
            let headers = [
                (LOCATION, link.to_string()),
                (CACHE_CONTROL, "no-store".to_string()),
            ];
            (StatusCode::TEMPORARY_REDIRECT, headers).into_response()
        }
        Err(why) => trouble(&why),
    }
}

fn trouble(why: &anyhow::Error) -> Response {
    eprintln!("problem: {why:#}");
    StatusCode::SERVICE_UNAVAILABLE.into_response()
}
