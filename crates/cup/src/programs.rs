//! Everything on this computer that hears from Astral by itself.

use std::path::Path;
use std::sync::Arc;

use shared::FromAstral;

use crate::screens::Screens;
use crate::talks::{Talks, ToSend};

pub struct Programs {
    pub talks: Talks,
    pub screens: Screens,
}

impl Programs {
    pub fn new(folder: &Path) -> Self {
        Self {
            talks: Talks::default(),
            screens: Screens::new(folder),
        }
    }

    pub fn heard(&self, said: FromAstral) {
        match said {
            FromAstral::Seated { .. } | FromAstral::Got { .. } | FromAstral::Heard { .. } => {
                self.talks.heard(said);
            }
            said => self.screens.heard(said),
        }
    }

    pub fn connected(&self, line: Arc<ToSend>) {
        self.talks.connected(line.clone());
        self.screens.connected(line);
    }

    pub fn disconnected(&self) {
        self.talks.disconnected();
        self.screens.disconnected();
    }
}
