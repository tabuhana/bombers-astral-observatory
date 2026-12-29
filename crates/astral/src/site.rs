//! The website: its page, and what every answer to a browser has in common.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, ensure};
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG, HOST, IF_NONE_MATCH, ORIGIN,
    REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use shared::fingerprint;
use url::{Origin, Url};

use crate::app::{Astral, NOTHING_HERE};
use crate::discord::Discord;

/// Where Discord sends a browser back to. Discord has it too, letter for letter.
pub const BACK: &str = "/site/sign-in/back";
const FRONT: &str = "index.html";
const BUILT_IN: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/page.rs"));

/// Nothing from outside, and no script or style written in the page itself.
const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
    img-src 'self' blob:; media-src blob:; connect-src 'self'; worker-src 'self'; \
    base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
const MAY_USE: &str = "microphone=(self), camera=(), geolocation=()";

pub struct Site {
    /// What a browser calls it, such as https://bombers.example.com.
    pub origin: String,
    host: String,
    pub discord: Discord,
    page: HashMap<String, File>,
}

struct File {
    bytes: Bytes,
    kind: &'static str,
    mark: String,
}

impl Site {
    /// With the page that is in this program.
    pub fn new(address: &Url, discord: &Discord) -> Result<Self> {
        Self::with_page(address, discord, BUILT_IN)
    }

    pub fn with_page(address: &Url, discord: &Discord, page: &[(&str, &[u8])]) -> Result<Self> {
        let origin = address.origin();
        ensure!(
            matches!(origin, Origin::Tuple(..)),
            "{address} is no website"
        );
        let origin = origin.ascii_serialization();
        let host = origin.split_once("://").map_or("", |(_, host)| host);
        let page = page.iter().map(|(name, bytes)| {
            let file = File {
                bytes: Bytes::copy_from_slice(bytes),
                kind: kind(name),
                mark: format!("\"{}\"", fingerprint(bytes)),
            };
            (name.to_string(), file)
        });
        Ok(Self {
            host: host.to_string(),
            page: page.collect(),
            discord: discord.coming_back_to(address.join(BACK)?.to_string()),
            origin,
        })
    }

    /// Whether the website was asked for, and not what `cup` uses.
    pub fn is_asked(&self, request: &Request) -> bool {
        let host = request.headers().get(HOST);
        let host = host.and_then(|host| host.to_str().ok());
        let host = host.or_else(|| request.uri().authority().map(|there| there.as_str()));
        host.is_some_and(|host| host.eq_ignore_ascii_case(&self.host))
    }

    fn file(&self, name: &str, asked: &HeaderMap) -> Option<Response> {
        let file = self.page.get(name)?;
        // A new Astral has a new page, and an old part of it wouldn't fit.
        let keep = match has_mark(name) {
            true => "public, max-age=31536000, immutable",
            false => "no-cache",
        };
        let headers = [(CACHE_CONTROL, keep), (ETAG, file.mark.as_str())];
        let known = asked.get(IF_NONE_MATCH).and_then(|mark| mark.to_str().ok());
        if known.is_some_and(|known| known.contains(&file.mark)) {
            return Some((StatusCode::NOT_MODIFIED, headers).into_response());
        }
        let mut answer = (headers, file.bytes.clone()).into_response();
        let headers = answer.headers_mut();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(file.kind));
        if name.ends_with(".js") {
            // The one that opens the page without internet looks after `/` too.
            let allowed = HeaderName::from_static("service-worker-allowed");
            headers.insert(allowed, HeaderValue::from_static("/"));
        }
        Some(answer)
    }
}

/// Such as `index-ou4k932i.js`: another file gets another name.
fn has_mark(name: &str) -> bool {
    let mark = name
        .rsplit_once('.')
        .and_then(|(start, _)| start.rsplit_once('-'));
    mark.is_some_and(|(_, mark)| {
        mark.len() == 8
            && mark.bytes().any(|one| one.is_ascii_digit())
            && mark.bytes().all(|one| one.is_ascii_alphanumeric())
    })
}

fn kind(name: &str) -> &'static str {
    match name.rsplit_once('.').map_or("", |(_, ends)| ends) {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

pub async fn front(State(astral): State<Arc<Astral>>, headers: HeaderMap) -> Response {
    file(&astral, FRONT, &headers)
}

pub async fn part(
    State(astral): State<Arc<Astral>>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    file(&astral, &name, &headers)
}

fn file(astral: &Astral, name: &str, headers: &HeaderMap) -> Response {
    let site = astral.site.as_ref();
    match site.and_then(|site| site.file(name, headers)) {
        Some(answer) => answer,
        None => NOTHING_HERE.into_response(),
    }
}

/// They may stop being friends at any moment, so a browser keeps nothing of it.
pub async fn not_kept(request: Request, next: Next) -> Response {
    let mut answer = next.run(request).await;
    let no = HeaderValue::from_static("no-store");
    answer.headers_mut().insert(CACHE_CONTROL, no);
    answer
}

/// Other sites under the same name count as this one for a cookie, so whatever changes
/// something has to come from the page itself.
pub async fn guard(State(astral): State<Arc<Astral>>, request: Request, next: Next) -> Response {
    let site = astral.site.as_ref();
    let from = request.headers().get(ORIGIN);
    let ours = from.is_some_and(|from| site.is_some_and(|site| *from == *site.origin));
    let only_looks = matches!(*request.method(), Method::GET | Method::HEAD);
    let mut answer = match only_looks || ours {
        true => next.run(request).await,
        false => StatusCode::FORBIDDEN.into_response(),
    };
    let headers = answer.headers_mut();
    headers
        .entry(CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    let policy = HeaderName::from_static("permissions-policy");
    let shared = HeaderName::from_static("cross-origin-resource-policy");
    for (name, value) in [
        (CONTENT_SECURITY_POLICY, POLICY),
        (REFERRER_POLICY, "same-origin"),
        (X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (policy, MAY_USE),
        (shared, "same-origin"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_with_a_mark_never_changes() {
        for name in ["index-ou4k932i.js", "index-0a1b2c3d.css"] {
            assert!(has_mark(name), "{name}");
        }
        for name in [
            "index.html",
            "page.js",
            "touch-icon.png",
            "icon-calendar.svg",
            "a-1.js",
        ] {
            assert!(!has_mark(name), "{name}");
        }
    }

    #[test]
    fn everything_in_the_page_is_of_a_known_kind_and_small() {
        assert!(BUILT_IN.iter().any(|(name, _)| *name == FRONT));
        for (name, bytes) in BUILT_IN {
            assert_ne!(kind(name), "application/octet-stream", "{name}");
            assert!(bytes.len() < 1024 * 1024, "{name} is too big");
        }
    }
}
