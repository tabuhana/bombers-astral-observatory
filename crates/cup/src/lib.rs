//! Communion: what passes between a computer and Astral. Typed `cup`.

mod astral;
mod browser;
mod device;
mod friends;
mod home;
mod inherit;
mod keys;
mod line;
mod local;
mod name;
mod off;
mod on;
mod sign_in;
mod status;
mod stay;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
pub use friends::{Act, page};
pub use home::Home;
pub use keys::{Keys, SystemKeys};
pub use local::{Answer, Ask, ask};
pub use stay::stay;
use tokio::task::spawn_blocking;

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

impl Cup {
    // Waiting for someone to type mustn't hold up anything else.
    async fn question(&self, question: String) -> Result<String> {
        let ask = self.ask.clone();
        spawn_blocking(move || ask(&question)).await?
    }
}

pub type Question = dyn Fn(&str) -> Result<String> + Send + Sync;
