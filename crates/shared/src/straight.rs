//! What two friends' `cup` have to know of each other to talk without Astral in between.

use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

pub const MOST_PLACES: usize = 8;
const LONGEST_KEY: usize = 128;

/// Where one `cup` can be knocked at, and how to know that it's the one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spot {
    /// The public half of a key made for this one time.
    pub key: String,
    pub places: Vec<SocketAddr>,
}

impl Spot {
    /// Whether a `cup` could have said it.
    pub fn makes_sense(&self) -> bool {
        (1..=LONGEST_KEY).contains(&self.key.len())
            && (1..=MOST_PLACES).contains(&self.places.len())
            && self.places.iter().all(can_be_knocked_at)
    }
}

/// Nothing that a whole network or a program of the system listens at.
fn can_be_knocked_at(place: &SocketAddr) -> bool {
    let whole = match place {
        SocketAddr::V4(place) => place.ip().is_broadcast(),
        SocketAddr::V6(_) => false,
    };
    let ip = place.ip().to_canonical();
    place.port() >= 1024 && !whole && !ip.is_multicast() && !ip.is_unspecified()
}

/// How it is with one friend, as Astral says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Straight {
    /// The friend is there, and waits for this one to join.
    There,
    /// Both are. Said again when the friend's places changed.
    Meet(Spot),
    /// The friend isn't there any more. Their line may just be gone.
    Gone,
    /// The friend closed it, said only to where both had joined.
    Left,
    /// They aren't friends, or it's a place that nobody can be at.
    No,
    /// Another computer of this same person took it over.
    Elsewhere,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_place_of_somebody_is_knocked_at() {
        let sense = |places: &[&str]| {
            let places = places.iter().map(|place| place.parse().unwrap()).collect();
            let key = "key".to_string();
            Spot { key, places }.makes_sense()
        };
        assert!(sense(&["203.0.113.7:50000", "[2001:db8::1]:50000"]));
        for bad in [
            "203.0.113.7:53",
            "255.255.255.255:50000",
            "224.0.0.251:5353",
            "0.0.0.0:50000",
            "[::ffff:224.0.0.1]:50000",
            "[ff02::1]:50000",
        ] {
            assert!(!sense(&["203.0.113.7:50000", bad]), "{bad}");
        }
        assert!(!sense(&[]) && !sense(&["203.0.113.7:50000"; 9]));
    }
}
