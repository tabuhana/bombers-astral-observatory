/// Where someone puts their own picture or banner, by its word. Everyone's are under it,
/// by the person's id and then the version.
pub const PICTURES: &str = "/pictures";

/// In bytes, as someone gives it.
pub const LARGEST_PICTURE: u64 = 10 * 1024 * 1024;

/// What kind of picture a version is, or None when it isn't one. Each time a picture
/// changes it's a new version, so what one shows never changes.
pub fn picture_type(version: &str) -> Option<&'static str> {
    let (name, ends) = version.split_once('.')?;
    if name.is_empty() || !name.bytes().all(|letter| letter.is_ascii_alphanumeric()) {
        return None;
    }
    match ends {
        "png" => Some("image/png"),
        "jpg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_never_a_way_somewhere_else() {
        assert_eq!(picture_type("01ABC.jpg"), Some("image/jpeg"));
        for bad in [
            "",
            "01ABC",
            ".png",
            "01ABC.exe",
            "01ABC.png.exe",
            "../a.png",
            "a/b.png",
            "a\\b.png",
            "c:a.png",
        ] {
            assert_eq!(picture_type(bad), None, "{bad}");
        }
    }
}
