//! Everything on this computer that hears from Astral by itself.

use std::sync::Arc;

use shared::FromAstral;

use crate::screens::Screens;
use crate::talks::{Talks, ToSend};

#[derive(Default)]
pub struct Programs {
    pub talks: Talks,
    pub screens: Screens,
}

impl Programs {
    pub fn heard(&self, said: FromAstral) {
        match said {
            FromAstral::Friends(friends) => self.screens.friends(friends),
            said => self.talks.heard(said),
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
