//! Quick notes: what someone puts up from their phone, until one of their computers has it.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Where `cup` takes the next one. Under it, by its id, are its files and `GOT`.
pub const QUICK: &str = "/quick";
pub const GOT: &str = "got";

/// In letters.
pub const LONGEST_NOTE: usize = 10_000;
pub const MOST_PHOTOS: usize = 5;
/// In bytes.
pub const LARGEST_PHOTO: u64 = 10 * 1024 * 1024;
pub const LARGEST_RECORDING: u64 = 25 * 1024 * 1024;
const RECORDING: &str = "recording";
const LONGEST_ID: usize = 40;

/// `File` is where a file of it is on this computer, once `cup` has it there.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct QuickNote<File = ()> {
    /// Made by the phone.
    pub id: String,
    /// Both in thousandths of a second since 1970, the first by the phone's clock.
    pub made: i64,
    pub came: i64,
    /// What the phone is called.
    pub from: String,
    pub words: String,
    pub files: Vec<QuickFile<File>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound(deserialize = "File: Deserialize<'de>"))]
pub struct QuickFile<File = ()> {
    pub part: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub size: u64,
    /// None when Astral lost it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<File>,
}

// What a note says must never end up in a log.
impl<File> fmt::Debug for QuickNote<File> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("QuickNote")
    }
}

impl<File> QuickFile<File> {
    /// `photo-1` to `photo-5` or `recording`, of a kind and a size that fit it.
    pub fn makes_sense(&self) -> bool {
        let photo = |number: &str| (1..=MOST_PHOTOS).any(|one| one.to_string() == number);
        let largest = match self.part.strip_prefix("photo-") {
            Some(number) if photo(number) && self.kind.starts_with("image/") => LARGEST_PHOTO,
            None if self.part == RECORDING && self.kind.starts_with("audio/") => LARGEST_RECORDING,
            _ => return false,
        };
        self.ends().is_some() && (1..=largest).contains(&self.size)
    }

    /// What its name ends with on a disk. None for a kind that isn't taken.
    pub fn ends(&self) -> Option<&'static str> {
        match self.kind.as_str() {
            "image/jpeg" => Some("jpg"),
            "image/png" => Some("png"),
            "audio/mp4" => Some("m4a"),
            "audio/webm" => Some("webm"),
            _ => None,
        }
    }
}

pub fn good_note_id(id: &str) -> bool {
    let fits =
        |letter: u8| letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == b'-';
    (8..=LONGEST_ID).contains(&id.len()) && id.bytes().all(fits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(part: &str, kind: &str, size: u64) -> QuickFile {
        QuickFile {
            part: part.to_string(),
            kind: kind.to_string(),
            size,
            file: None,
        }
    }

    #[test]
    fn only_a_few_photos_and_one_recording_go_along() {
        for good in [
            file("photo-1", "image/jpeg", 1),
            file("photo-5", "image/png", LARGEST_PHOTO),
            file("recording", "audio/mp4", LARGEST_RECORDING),
        ] {
            assert!(good.makes_sense(), "{good:?}");
        }
        for bad in [
            file("photo-0", "image/jpeg", 1),
            file("photo-6", "image/jpeg", 1),
            file("photo-01", "image/jpeg", 1),
            file("photo-1", "image/svg+xml", 1),
            file("photo-1", "audio/mp4", 1),
            file("photo-1", "image/jpeg", 0),
            file("photo-1", "image/jpeg", LARGEST_PHOTO + 1),
            file("recording", "image/png", 1),
            file("../photo-1", "image/png", 1),
        ] {
            assert!(!bad.makes_sense(), "{bad:?}");
        }
    }

    #[test]
    fn an_id_is_never_a_way_somewhere_else() {
        assert!(good_note_id("0190f3c2-7a6b-7c1d-9e2f-4b5a6c7d8e9f"));
        for bad in ["", "short", "../../../etc", "Capitals-1", "a b c d e f"] {
            assert!(!good_note_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_note_keeps_its_shape() {
        let note = QuickNote {
            id: "note-one".to_string(),
            made: 1,
            came: 2,
            from: "iPhone".to_string(),
            words: "Shirt".to_string(),
            files: vec![QuickFile {
                part: "photo-1".to_string(),
                kind: "image/jpeg".to_string(),
                size: 3,
                file: Some("C:/photo-1.jpg".to_string()),
            }],
        };
        let line = r#"{"id":"note-one","made":1,"came":2,"from":"iPhone","words":"Shirt","files":[{"part":"photo-1","type":"image/jpeg","size":3,"file":"C:/photo-1.jpg"}]}"#;
        assert_eq!(serde_json::to_string(&note).unwrap(), line);
    }
}
