//! Who a browser belongs to. Only Astral reads and writes these cookies.

use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::app::Astral;
use crate::devices::Visitor;
use crate::problem::Problem;

/// With this in front, a browser takes it only from this very address.
pub const KEY: &str = "__Host-bombers";
/// Holds the steps of one sign-in together.
pub const BEGUN: &str = "__Host-begun";

/// As long as a browser keeps one at all.
const LONG: i64 = 400 * 24 * 60 * 60;

pub type Cookie = [(HeaderName, String); 1];

impl FromRequestParts<Arc<Astral>> for Visitor {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, astral: &Arc<Astral>) -> Result<Self, Response> {
        let nobody = || StatusCode::UNAUTHORIZED.into_response();
        let key = cookie(&parts.headers, KEY).ok_or_else(nobody)?;
        let visitor = astral.store.visitor(key).await;
        visitor
            .map_err(|error| Problem::from(error).into_response())?
            .ok_or_else(nobody)
    }
}

pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let all = headers.get_all(COOKIE).iter();
    let mut all = all
        .filter_map(|line| line.to_str().ok())
        .flat_map(|line| line.split(';'))
        .filter_map(|one| one.trim().split_once('='));
    all.find(|(called, _)| *called == name)
        .map(|(_, value)| value)
}

/// Gone with the browser when it doesn't stay.
pub fn key(value: &str, stays: bool) -> Cookie {
    set(KEY, value, stays.then_some(LONG))
}

pub fn begun(value: &str, lasts: i64) -> Cookie {
    set(BEGUN, value, Some(lasts))
}

pub fn forget(name: &str) -> Cookie {
    set(name, "", Some(0))
}

fn set(name: &str, value: &str, lasts: Option<i64>) -> Cookie {
    let lasts = lasts.map_or(String::new(), |lasts| format!("; Max-Age={lasts}"));
    let cookie = format!("{name}={value}; Path=/; HttpOnly; Secure; SameSite=Lax{lasts}");
    [(SET_COOKIE, cookie)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cookie_is_found_among_others() {
        let mut headers = HeaderMap::new();
        headers.append(COOKIE, "a=1; __Host-begun=two".parse().unwrap());
        headers.append(COOKIE, "__Host-bombers=three=".parse().unwrap());

        assert_eq!(cookie(&headers, BEGUN), Some("two"));
        assert_eq!(cookie(&headers, KEY), Some("three="));
        assert_eq!(cookie(&headers, "begun"), None);
    }
}
