/// A file in a message that isn't a picture, in bytes.
pub const LARGEST_FILE: u64 = 25 * 1024 * 1024;
/// How long Astral keeps one, in seconds. The message stays.
pub const FILE_STAYS: i64 = 30 * 24 * 60 * 60;

const LONGEST: usize = 120;
const LONGEST_END: usize = 20;

/// Somebody else's name for a file, made into one that can be used on this computer: no
/// way to another folder, nothing Windows keeps for itself, and nothing unseen in it, so
/// that a program can't look like a picture.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let seen = last.chars().filter(|one| !unseen(*one));
    let plain = seen.map(|one| match one {
        '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
        one if one.is_control() => '_',
        one => one,
    });
    let plain: String = plain.collect();
    let plain = plain.trim_start().trim_end_matches(['.', ' ']);
    let (start, end) = match plain.rsplit_once('.') {
        Some((start, end)) if !start.is_empty() && end.chars().count() <= LONGEST_END => {
            (start, format!(".{end}"))
        }
        _ => (plain, String::new()),
    };
    let start: String = start.chars().take(LONGEST - end.chars().count()).collect();
    let stem = start.split('.').next().unwrap_or_default().trim_end();
    match () {
        () if start.is_empty() => "file".to_string(),
        () if windows_keeps(stem) => format!("_{start}{end}"),
        () => format!("{start}{end}"),
    }
}

/// These turn the rest around, or take no room.
fn unseen(one: char) -> bool {
    matches!(one, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn windows_keeps(stem: &str) -> bool {
    let stem = stem.to_lowercase();
    let numbered = |start| {
        let number = stem.strip_prefix(start).unwrap_or_default();
        let mut number = number.chars();
        let one = number
            .next()
            .is_some_and(|one| "123456789¹²³".contains(one));
        one && number.next().is_none()
    };
    ["con", "prn", "aux", "nul", "conin$", "conout$"].contains(&stem.as_str())
        || numbered("com")
        || numbered("lpt")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_somebody_else_can_do_nothing_here() {
        for (given, kept) in [
            ("dinner.pdf", "dinner.pdf"),
            ("夕食 2.tar.gz", "夕食 2.tar.gz"),
            ("../../start/bad.exe", "bad.exe"),
            ("C:\\Windows\\bad.exe", "bad.exe"),
            ("mask.png:hidden", "mask.png_hidden"),
            ("mask\u{202e}gnp.exe", "maskgnp.exe"),
            ("mask.png\u{200b}.exe ... ", "mask.png.exe"),
            ("a\nb\0.txt", "a_b_.txt"),
            ("CON", "_CON"),
            ("nul.tar.gz", "_nul.tar.gz"),
            ("com1.txt", "_com1.txt"),
            ("LPT².txt", "_LPT².txt"),
            ("common.txt", "common.txt"),
            (".gitignore", ".gitignore"),
            ("..", "file"),
            ("  ", "file"),
            ("", "file"),
        ] {
            assert_eq!(safe_name(given), kept, "{given:?}");
        }
        let long = safe_name(&format!("{}.mp4", "x".repeat(500)));
        assert!(long.chars().count() == LONGEST && long.ends_with("x.mp4"));
        let odd = safe_name(&format!("a.{}", "x".repeat(500)));
        assert_eq!(odd.chars().count(), LONGEST);
    }
}
