use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::Astral;

const MINUTE: Duration = Duration::from_secs(60);

/// How often one place can call in a minute.
pub struct Limit {
    calls: Mutex<HashMap<IpAddr, (Instant, u32)>>,
    most: u32,
}

impl Limit {
    pub fn new(most: u32) -> Self {
        Self {
            calls: Mutex::default(),
            most,
        }
    }

    fn allows(&self, caller: IpAddr, now: Instant) -> bool {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.retain(|_, (since, _)| now.duration_since(*since) < MINUTE);
        let (_, count) = calls.entry(home(caller)).or_insert((now, 0));
        *count += 1;
        *count <= self.most
    }
}

/// For every door that anyone can try, or where something could be guessed.
pub async fn limit(
    State(astral): State<Arc<Astral>>,
    from: ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    within(&astral.limit, from, request, next).await
}

/// For those that only answer someone signed in, about what is theirs, and for the library,
/// where many games are fetched at once. Everyone in one home shares it, with their phones
/// and their computers.
pub async fn at_home(
    State(astral): State<Arc<Astral>>,
    from: ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    within(&astral.limit_at_home, from, request, next).await
}

/// The same for the pictures in a page, so that they never keep a message waiting.
pub async fn pictures_at_home(
    State(astral): State<Arc<Astral>>,
    from: ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    within(&astral.limit_of_pictures, from, request, next).await
}

async fn within(
    limit: &Limit,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let caller = caller(from.ip(), request.headers());
    if limit.allows(caller, Instant::now()) {
        next.run(request).await
    } else {
        let slow = "Too many tries. Wait a minute.";
        (StatusCode::TOO_MANY_REQUESTS, slow).into_response()
    }
}

// On the VPS everything comes through Caddy, on the same machine, which says last
// who it was for. From anywhere else that header could be made up.
fn caller(from: IpAddr, headers: &HeaderMap) -> IpAddr {
    let forwarded = || {
        let last = headers.get_all("x-forwarded-for").iter().next_back()?;
        last.to_str().ok()?.rsplit(',').next()?.trim().parse().ok()
    };
    match from.is_loopback() {
        true => forwarded().unwrap_or(from),
        false => from,
    }
}

// One home has a whole /64 of IPv6 addresses.
fn home(caller: IpAddr) -> IpAddr {
    match caller.to_canonical() {
        IpAddr::V6(address) => {
            Ipv6Addr::from_bits(address.to_bits() & !u128::from(u64::MAX)).into()
        }
        address => address,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn one_place_runs_out_and_gets_a_new_minute() {
        let limit = Limit::new(2);
        let now = Instant::now();

        assert!(limit.allows(ip("1.1.1.1"), now) && limit.allows(ip("1.1.1.1"), now));
        assert!(!limit.allows(ip("1.1.1.1"), now));
        assert!(limit.allows(ip("2.2.2.2"), now));
        assert!(limit.allows(ip("1.1.1.1"), now + MINUTE));
    }

    #[test]
    fn a_home_is_one_place_on_ipv6() {
        assert_eq!(home(ip("2001:db8:0:1::5")), home(ip("2001:db8:0:1:9::")));
        assert_ne!(home(ip("2001:db8:0:1::5")), home(ip("2001:db8:0:2::5")));
        assert_eq!(home(ip("::ffff:1.1.1.1")), ip("1.1.1.1"));
    }

    #[test]
    fn only_caddy_is_believed_about_who_is_calling() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "9.9.9.9, 1.1.1.1".parse().unwrap());

        assert_eq!(caller(ip("127.0.0.1"), &headers), ip("1.1.1.1"));
        assert_eq!(caller(ip("3.3.3.3"), &headers), ip("3.3.3.3"));
        assert_eq!(caller(ip("127.0.0.1"), &HeaderMap::new()), ip("127.0.0.1"));
    }
}
