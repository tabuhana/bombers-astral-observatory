//! Everything `cup` and Astral send each other, written once so they can't disagree.

mod admin;
mod calls;
mod device;
mod direct;
mod emoji;
mod files;
mod friends;
mod library;
mod lobbies;
mod messages;
mod name;
mod news;
mod offer;
mod old;
mod outbox;
mod pictures;
mod places;
mod profile;
mod quick;
mod secret;
mod space;
mod status;
mod straight;
pub mod stun;
mod themes;
mod things;

use serde::{Deserialize, Serialize};

pub use admin::{ADMIN, Decide, Decided, Everyone, Role, Someone};
pub use calls::{
    Call, CallEnd, CallHeard, CallNow, CallPerson, CallSeat, CallWhy, Caller, InCall,
    LARGEST_PASSED, MOST_IN_CALL, Ringing, Rung,
};
pub use device::{
    DEVICES, Device, Digits, Kind, LetIn, PHONE_CODE, PHONE_DIGITS, PhoneCode, SignedIn,
};
pub use direct::{Between, Direct, Passes, Passing, With as DirectWith};
pub use emoji::good_emoji;
pub use files::{FILE_STAYS, LARGEST_FILE, safe_name};
pub use friends::{Change, Changed, FRIENDS, Friends, Other, friend_code};
pub use library::{
    FILES, LARGEST_LIST, LIBRARY, LIBRARY_KEY, LIST, LibraryKeys, List, Missing, Need, Opened,
    SPARE_KEY, Sealed, Version, good_file, good_thing, good_version, inside, newer,
};
pub use lobbies::{
    End, Heard, Host, InLobby, Invite, Invited, LARGEST_KEPT, LARGEST_PLACE, LARGEST_SAID, Lobby,
    MOST_SEATS, Make, Member, Play, SEAT_WAITS, Say, SentInvite, To, ToAstral, Why,
};
pub use messages::{
    Attached, Called, Chat, Do, LONGEST_MESSAGE, LookUp, MESSAGE_FILES, MESSAGE_PICTURES,
    MOST_EMOJI, MOST_PINS, MOST_REACTIONS, Match, Message, Near, PAGE, Page, Picture, Reaction,
    Reply, Told, Unsent, Uploaded, With,
};
pub use name::good_name;
pub use news::News;
pub use offer::{GET, OFFER, Offer, Offered, number_in};
pub use old::{OLD, Old};
pub use outbox::Outbox;
pub use pictures::{LARGEST_PICTURE, PICTURES, picture_type};
pub use places::{Found, Look, PLACES, Place};
pub use profile::{Edit, Edited, Filled, Group, Mine, PROFILE, Said, Shown, Theirs, good_group};
pub use quick::{
    GOT, LARGEST_PHOTO, LARGEST_RECORDING, LONGEST_NOTE, MOST_PHOTOS, QUICK, QuickFile, QuickNote,
    good_note_id,
};
use secret::FINGERPRINT;
pub use secret::{fingerprint, new_digits, new_secret};
pub use space::{SPACE, Space, Takes, size};
pub use status::{STATUS, Status};
pub use straight::{MOST_PLACES, Spot, Straight};
pub use themes::{
    Entry, LONGEST_THEME, MARK, MOST_THEMES, THEMES, Theme, ThemeChange, ThemeChanged, Themes,
    WALLPAPERS, WORN, Wallpaper, Was, Worn, good_theme_key,
};
pub use things::{ABOUT, BANNER, BIRTHDAY, LOCATION, PICTURE, ROW, THINGS, TIMEZONE, Thing};

/// Where a browser goes to sign in, with `Start` in the address.
pub const SIGN_IN: &str = "/sign-in";
/// Where `cup` trades a `Claim` for its key.
pub const CLAIM: &str = "/sign-in/claim";
/// The line `cup` holds open while it is on, with its key as the bearer.
pub const CONNECT: &str = "/connect";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Start {
    /// Where `cup` waits on its own computer for the browser to come back.
    pub port: u16,
    /// The fingerprint of a secret only this `cup` has.
    pub proof: String,
}

impl Start {
    /// Whether a `cup` could have asked this. Anyone can call Astral.
    pub fn makes_sense(&self) -> bool {
        self.port >= 1024 && self.proof.len() == FINGERPRINT
    }
}

/// What the browser brings back to `cup`, in the address.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Back {
    /// Missing when signing in didn't work.
    pub code: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Claim {
    pub code: String,
    /// What `Start::proof` is the fingerprint of.
    pub secret: String,
    pub device: Device,
    /// What someone new picked to be called.
    pub name: Option<String>,
}

/// What Astral says to a `Claim`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum Claimed {
    SignedIn {
        key: String,
    },
    /// Nobody here yet: claim again with this code and a name.
    New {
        code: String,
        suggested: Option<String>,
    },
}

/// What Astral says over the open line.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum FromAstral {
    /// Always first.
    Hello {
        name: String,
        /// Where it says which address a `cup` is seen from, when it does.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        finder: Option<u16>,
    },
    /// A program is in a lobby now, or back in it.
    Seated {
        talk: u32,
        lobby: String,
        /// Shows that it's the same program when it comes back.
        chair: String,
        /// Another one after Astral started again, and then nothing said before counts.
        run: String,
        /// Hears everything after this `n`.
        after: u64,
        /// The last `count` Astral has from it.
        got: u64,
    },
    /// Everything up to this `count` arrived.
    Got {
        talk: u32,
        count: u64,
    },
    Heard {
        talk: u32,
        /// Counts what is said in a lobby. Only `Heard::Said` has one.
        n: Option<u64>,
        heard: Heard,
    },
    /// The whole list, once it was asked for with `ToAstral::Friends`, and again whenever
    /// something in it is different.
    Friends(Friends),
    /// This page may look different to them now: a friend's, or their own.
    Profile {
        of: String,
    },
    /// Every chat, once it was asked for with `ToAstral::Friends`, before anything else
    /// about one. Again when a friendship begins or ends.
    Chats {
        you: String,
        chats: Vec<Chat>,
    },
    /// A new message, or one that changed. `Chat` always follows.
    Message {
        friend: String,
        message: Message,
    },
    Chat {
        chat: Chat,
    },
    /// A friend is writing, for the next few seconds.
    Writing {
        friend: String,
    },
    Straight {
        friend: String,
        now: Straight,
    },
    /// A program is in a call now, or back in it.
    InCall {
        talk: u32,
        seat: CallSeat,
    },
    /// For a program that asked with `ToAstral::Calls`.
    Call {
        talk: u32,
        heard: CallHeard,
    },
    /// A phone took the code that this `cup` shows, and has to show the right digits.
    Phone {
        asking: String,
        #[serde(flatten)]
        device: Device,
        /// In seconds since 1970.
        until: i64,
    },
    /// Their list of devices is different.
    Devices {
        /// When someone has just signed in.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new: Option<Device>,
    },
    /// Once it was asked for with `ToAstral::Friends`, and again whenever it's different.
    Themes(Themes),
    /// The same, for how many quick notes can be fetched.
    Quick {
        waiting: u32,
    },
    /// The answer to a `Do` or a `LookUp`.
    Told {
        ask: u32,
        told: Told,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_over_the_line_keeps_its_shape() {
        let hello = FromAstral::Hello {
            name: "Anju".to_string(),
            finder: None,
        };
        let text = r#"{"says":"hello","name":"Anju"}"#;

        assert_eq!(serde_json::to_string(&hello).unwrap(), text);
        assert_eq!(serde_json::from_str::<FromAstral>(text).unwrap(), hello);
    }
}
