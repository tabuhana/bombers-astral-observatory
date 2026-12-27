//! Everything on this computer that hears from Astral by itself.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use shared::FromAstral;

use crate::direct::Directs;
use crate::screens::Screens;
use crate::talks::{Talks, ToSend};

pub struct Programs {
    pub talks: Talks,
    pub screens: Arc<Screens>,
    pub directs: Arc<Directs>,
}

impl Programs {
    pub fn new(folder: &Path) -> Self {
        let screens = Arc::new(Screens::new(folder));
        Self {
            talks: Talks::default(),
            directs: Arc::new(Directs::new(folder, screens.clone())),
            screens,
        }
    }

    pub fn heard(&self, said: FromAstral) {
        match said {
            FromAstral::Seated { .. } | FromAstral::Got { .. } | FromAstral::Heard { .. } => {
                self.talks.heard(said);
            }
            FromAstral::Straight { friend, now } => self.directs.heard(friend, now),
            said => {
                match &said {
                    FromAstral::Friends(friends) => {
                        let all = friends.online.iter().chain(&friends.offline);
                        let all = all.map(|friend| friend.id.clone());
                        self.directs.friends_are(all.collect());
                    }
                    FromAstral::Chats { you, .. } => self.directs.belongs_to(you),
                    _ => {}
                }
                self.screens.heard(said);
            }
        }
    }

    pub fn connected(&self, line: Arc<ToSend>, finder: Option<SocketAddr>) {
        self.talks.connected(line.clone());
        self.screens.connected(line.clone());
        self.directs.connected(line, finder);
    }

    pub fn disconnected(&self) {
        self.talks.disconnected();
        self.screens.disconnected();
        self.directs.disconnected();
    }
}
