use serde::{Deserialize, Serialize};

/// Where someone sees how much they keep on Astral.
pub const SPACE: &str = "/space";

/// Everything here is in bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Space {
    pub used: u64,
    /// None for an admin, who has none.
    pub limit: Option<u64>,
    /// What takes the most comes first.
    pub things: Vec<Takes>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Takes {
    /// In words, like `banner` or `saved matches`.
    pub what: String,
    pub size: u64,
}

/// A size to read, like `2.1 MB`. Never more than it is.
pub fn size(bytes: u64) -> String {
    let units = [("GB", 1 << 30), ("MB", 1 << 20), ("KB", 1 << 10)];
    let Some((unit, one)) = units.into_iter().find(|(_, one)| bytes >= *one) else {
        return format!("{bytes} bytes");
    };
    let whole = bytes / one;
    match bytes % one * 10 / one {
        tenths @ 1.. if whole < 10 => format!("{whole}.{tenths} {unit}"),
        _ => format!("{whole} {unit}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_short_and_never_too_much() {
        for (bytes, said) in [
            (0, "0 bytes"),
            (1023, "1023 bytes"),
            (1024, "1 KB"),
            (2_300_000, "2.1 MB"),
            (12_000_000, "11 MB"),
            ((1 << 30) - 1, "1023 MB"),
            (1 << 30, "1 GB"),
            (u64::MAX, "17179869183 GB"),
        ] {
            assert_eq!(size(bytes), said);
        }
    }
}
