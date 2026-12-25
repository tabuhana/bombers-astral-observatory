//! Hands out what is the same for everybody. It asks nobody who they are, and can only
//! read the library: putting something in it is done from the user's PC.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, LOCATION};
use axum::response::{IntoResponse, Response};
use bucket::Bucket;
use shared::{FILES, LARGEST_LIST, LIST, good_file};
use tokio::sync::Mutex;

use crate::app::Astral;

// Time to begin fetching. One that has begun can take as long as it needs.
const LINK: Duration = Duration::from_secs(5 * 60);

pub struct Library {
    pub bucket: Option<Bucket>,
    list: Mutex<Option<(Instant, String)>>,
}

impl Library {
    pub fn new(bucket: Option<Bucket>) -> Self {
        let list = Mutex::default();
        Self { bucket, list }
    }

    /// None when nothing was ever put up.
    async fn list(&self, bucket: &Bucket, fresh: Duration) -> Result<Option<String>> {
        // Whoever comes while it's being fetched waits for that one.
        let mut list = self.list.lock().await;
        if let Some((when, text)) = &*list
            && when.elapsed() < fresh
        {
            return Ok(Some(text.clone()));
        }
        match read(bucket).await {
            Ok(Some(text)) => {
                *list = Some((Instant::now(), text.clone()));
                Ok(Some(text))
            }
            Ok(None) => Ok(None),
            Err(why) => match &*list {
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

async fn read(bucket: &Bucket) -> Result<Option<String>> {
    let Some(mut found) = bucket.get(LIST).await? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    while let Some(more) = found.chunk().await? {
        bytes.extend_from_slice(&more);
        if bytes.len() > LARGEST_LIST {
            bail!("the library's list is too big");
        }
    }
    let text = String::from_utf8(bytes).context("the library's list isn't text")?;
    Ok(Some(text))
}

pub async fn list(State(astral): State<Arc<Astral>>) -> Response {
    let Some(bucket) = &astral.library.bucket else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match astral.library.list(bucket, astral.pace.list).await {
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
    match bucket.link(&format!("{FILES}/{file}"), LINK) {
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
