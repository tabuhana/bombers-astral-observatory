use serde::{Deserialize, Serialize};

/// Where a place is looked up.
pub const PLACES: &str = "/places";

/// A town or a city, never anything closer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    pub region: String,
    pub country: String,
    pub timezone: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl Place {
    pub fn label(&self) -> String {
        let parts = [&self.name, &self.region, &self.country];
        let parts: Vec<&str> = parts
            .into_iter()
            .map(String::as_str)
            .filter(|part| !part.is_empty())
            .collect();
        parts.join(", ")
    }
}

/// One of the places Astral knows. Its number is how to pick it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub number: i64,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "look", rename_all = "kebab-case")]
pub enum Look {
    Called {
        name: String,
    },
    /// Blurred by `cup` first. Astral doesn't keep it.
    Near {
        latitude: f64,
        longitude: f64,
    },
}
