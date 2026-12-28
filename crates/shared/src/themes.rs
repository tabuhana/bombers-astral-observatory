//! Someone's themes, which Astral carries from one of their devices to the others. What a
//! theme says is between those.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where themes are changed. One is read under it by its key, and a wallpaper by its mark.
pub const THEMES: &str = "/themes";
/// Under `THEMES`.
pub const WALLPAPERS: &str = "/themes/wallpapers";
/// What stands in the place of a key for the one that is worn.
pub const WORN: &str = "worn";

/// In bytes, as JSON.
pub const LONGEST_THEME: usize = 16 * 1024;
pub const MOST_THEMES: usize = 200;
/// How long a mark is.
pub const MARK: usize = crate::secret::FINGERPRINT;
const KEY: usize = 16;

/// All that Astral has, without a word of any theme.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Themes {
    /// Whose they are, by id.
    pub you: String,
    /// Whether wallpapers may be here at all.
    pub wallpapers: bool,
    pub worn: Option<Worn>,
    pub themes: Vec<Entry>,
    /// The keys of deleted ones, for good.
    pub gone: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Worn {
    pub mark: String,
    /// In thousandths of a second since 1970, by the clock of the computer it was picked on.
    pub picked: i64,
    pub wallpaper: Wallpaper,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub key: String,
    /// The fingerprint of the words, worked out by Astral.
    pub mark: String,
    pub wallpaper: Wallpaper,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub mark: String,
    pub words: Value,
    pub wallpaper: Wallpaper,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum Wallpaper<Which = String> {
    /// There may be one, but Astral doesn't have it.
    NotSent,
    None,
    There {
        small: Which,
        large: Which,
    },
}

/// What a theme was when someone began to change it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Was {
    pub mark: String,
    /// Of the large picture, when there is one.
    pub large: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum ThemeChange<Which = String> {
    Keep {
        key: String,
        /// None for a new one.
        from: Option<Was>,
        words: Value,
        wallpaper: Wallpaper<Which>,
    },
    Delete {
        key: String,
        from: Option<Was>,
    },
    Wear {
        picked: i64,
        words: Value,
        wallpaper: Wallpaper<Which>,
    },
    /// Whether wallpapers may be here. When not, the ones that are get deleted.
    Wallpapers {
        on: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum ThemeChanged {
    Done {
        now: Option<Was>,
        /// Why it's there without its picture, in words to show.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<String>,
    },
    /// These pictures first, by their marks. Only `cup` hears it.
    Send {
        missing: Vec<String>,
    },
    /// Someone else was faster. Nothing changed.
    Other {
        now: Was,
    },
    /// It was deleted elsewhere.
    Gone,
    No {
        why: String,
    },
}

// What a theme says must never end up in a log.
impl fmt::Debug for Theme {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("Theme")
    }
}

impl<Which> fmt::Debug for ThemeChange<Which> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("ThemeChange")
    }
}

impl Wallpaper {
    pub fn large(&self) -> Option<&String> {
        match self {
            Self::There { large, .. } => Some(large),
            _ => None,
        }
    }
}

/// A theme's key: 16 small letters and digits, so never `WORN`.
pub fn good_theme_key(key: &str) -> bool {
    let fits = |letter: u8| letter.is_ascii_lowercase() || letter.is_ascii_digit();
    key.len() == KEY && key.bytes().all(fits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_never_a_way_somewhere_else() {
        assert!(good_theme_key("k3f9a7c1k3f9a7c1"));
        for bad in ["", WORN, "K3F9A7C1K3F9A7C1", "../9a7c1k3f9a7c1", "k3f9"] {
            assert!(!good_theme_key(bad), "{bad}");
        }
    }

    #[test]
    fn what_bombers_and_cup_say_about_themes_keeps_its_shape() {
        let line = r#"{"do":"keep","key":"k3f9a7c1k3f9a7c1","from":{"mark":"m","large":null},"words":{"name":"Night Sea"},"wallpaper":{"says":"there","small":"s","large":"l"}}"#;
        let keep: ThemeChange = serde_json::from_str(line).unwrap();
        assert_eq!(serde_json::to_string(&keep).unwrap(), line);
        assert_eq!(format!("{keep:?}"), "ThemeChange");

        let themes = Themes {
            you: "a".to_string(),
            wallpapers: false,
            worn: Some(Worn {
                mark: "m".to_string(),
                picked: 3,
                wallpaper: Wallpaper::NotSent,
            }),
            themes: vec![Entry {
                key: "k".to_string(),
                mark: "n".to_string(),
                wallpaper: Wallpaper::None,
            }],
            gone: vec!["g".to_string()],
        };
        let line = r#"{"you":"a","wallpapers":false,"worn":{"mark":"m","picked":3,"wallpaper":{"says":"not-sent"}},"themes":[{"key":"k","mark":"n","wallpaper":{"says":"none"}}],"gone":["g"]}"#;
        assert_eq!(serde_json::to_string(&themes).unwrap(), line);

        let done = ThemeChanged::Done {
            now: None,
            why: None,
        };
        let line = r#"{"says":"done","now":null}"#;
        assert_eq!(serde_json::to_string(&done).unwrap(), line);
    }
}
