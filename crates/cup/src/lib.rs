//! Communion: what passes between a computer and Astral. Typed `cup`.

mod admin;
mod astral;
mod beside;
mod browser;
mod calls;
mod device;
mod direct;
mod friends;
mod get;
mod groups;
mod here;
mod home;
mod inherit;
mod keys;
mod line;
mod lines;
mod local;
mod name;
mod off;
mod on;
mod p2p;
mod pictures;
mod places;
mod profile;
mod programs;
mod quick;
mod recent;
mod save;
mod screens;
mod sign_in;
mod space;
mod status;
mod stay;
pub mod straight;
mod talks;
mod themes;
mod unpack;
mod unsent;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
pub use friends::{Act, page};
pub use get::{Get, Not, Reason, Told, get};
pub use here::here;
pub use home::Home;
pub use keys::{Keys, SystemKeys};
pub use local::{Answer, Ask, Phone, Program, Screen, ask};
pub use profile::my_page;
pub use save::Part;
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
    /// About where it is, when it says.
    pub here: Arc<Where>,
}

impl Cup {
    // Waiting for someone to type mustn't hold up anything else.
    async fn question(&self, question: String) -> Result<String> {
        let ask = self.ask.clone();
        spawn_blocking(move || ask(&question)).await?
    }
}

pub type Where = dyn Fn() -> Option<(f64, f64)> + Send + Sync;
pub type Question = dyn Fn(&str) -> Result<String> + Send + Sync;
