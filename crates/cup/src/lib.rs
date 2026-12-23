//! Communion: what passes between a computer and Astral. Typed `cup`.

mod browser;
mod device;
mod home;
mod inherit;
mod keys;
mod line;
mod local;
mod name;
mod off;
mod on;
mod sign_in;
mod stay;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
pub use home::Home;
pub use keys::{Keys, SystemKeys};
pub use local::{Answer, Ask, ask};
pub use stay::stay;

/// What the commands need from the computer they run on.
pub struct Cup {
    pub home: Home,
    pub keys: Arc<dyn Keys>,
    /// `cup` itself, to start again in the background.
    pub program: PathBuf,
    /// Shows someone a web page.
    pub show: Box<dyn Fn(&str) + Send + Sync>,
    /// Asks someone a question, and waits for what they type.
    pub ask: Arc<Question>,
}

pub type Question = dyn Fn(&str) -> Result<String> + Send + Sync;
