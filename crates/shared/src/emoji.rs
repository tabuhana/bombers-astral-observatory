use unicode_properties::UnicodeEmoji;
use unicode_segmentation::UnicodeSegmentation;

const LONGEST: usize = 64;
const KEYCAP: char = '\u{20e3}';

/// One emoji and nothing else, or None. A flag, a family and a skin tone are one.
pub fn good_emoji(typed: &str) -> Option<&str> {
    let emoji = typed.trim();
    let first = emoji.chars().next()?;
    // On its own a digit is only a digit.
    let drawn = !first.is_ascii() || emoji.contains(KEYCAP);
    let good = emoji.len() <= LONGEST
        && emoji.graphemes(true).count() == 1
        && first.is_emoji_char()
        && emoji
            .chars()
            .all(UnicodeEmoji::is_emoji_char_or_emoji_component);
    (good && drawn).then_some(emoji)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reaction_is_one_emoji() {
        for good in ["👍", "❤️", "👍🏽", "👨‍👩‍👧", "🇯🇵", "1️⃣", " 🎂 ", "🏴󠁧󠁢󠁳󠁣󠁴󠁿"]
        {
            assert_eq!(good_emoji(good), Some(good.trim()), "{good}");
        }
        for bad in [
            "", " ", "a", "1", "👍👍", "hey", "👍a", "あ", "^", "\u{200d}",
        ] {
            assert_eq!(good_emoji(bad), None, "{bad}");
        }
    }
}
