use jiff::civil::Date;
use jiff::tz::TimeZone;

/// Something a profile can hold.
#[derive(Debug, PartialEq)]
pub struct Thing {
    /// How it is typed and kept.
    pub word: &'static str,
    pub title: &'static str,
    kind: Kind,
}

#[derive(Debug, PartialEq)]
enum Kind {
    Picture,
    /// A picture of their own, or a name like a `Choice`.
    Banner,
    Words,
    Place,
    Zone,
    Birthday,
    Account,
    /// A few words by the picture.
    Line,
    /// The name of something in the set that comes with Bombers. Astral doesn't know
    /// which there are, and a Bombers without it shows the plain one.
    Choice,
    /// The same, or a picture of their own.
    Worn,
    /// Up to so many.
    Colors(usize),
}

pub const PICTURE: &str = "picture";
pub const BANNER: &str = "banner";
pub const ABOUT: &str = "about";
pub const LOCATION: &str = "location";
pub const TIMEZONE: &str = "timezone";
pub const BIRTHDAY: &str = "birthday";

const LONGEST_WORDS: usize = 500;
const LONGEST_ACCOUNT: usize = 100;
const LONGEST_LINE: usize = 60;
const LONGEST_CHOICE: usize = 40;

/// What a friend's row in a list looks like.
pub const ROW: [&str; 5] = [
    "nameplate",
    "decoration",
    "name-font",
    "name-effect",
    "name-color",
];

/// In the order a profile shows them.
pub const THINGS: [Thing; 27] = [
    thing(PICTURE, "Picture", Kind::Picture),
    thing(BANNER, "Banner", Kind::Banner),
    thing(ABOUT, "About", Kind::Words),
    thing(LOCATION, "Location", Kind::Place),
    thing(TIMEZONE, "Time zone", Kind::Zone),
    thing(BIRTHDAY, "Birthday", Kind::Birthday),
    thing("spotify", "Spotify", Kind::Account),
    thing("instagram", "Instagram", Kind::Account),
    thing("snapchat", "Snapchat", Kind::Account),
    thing("patreon", "Patreon", Kind::Account),
    thing("twitch", "Twitch", Kind::Account),
    thing("youtube", "YouTube", Kind::Account),
    thing("tiktok", "TikTok", Kind::Account),
    thing("x", "X", Kind::Account),
    thing("reddit", "Reddit", Kind::Account),
    thing("github", "GitHub", Kind::Account),
    thing("steam", "Steam", Kind::Account),
    thing("discord", "Discord", Kind::Account),
    thing("bubble", "Short line", Kind::Line),
    thing("nameplate", "Nameplate", Kind::Worn),
    thing("decoration", "Decoration", Kind::Worn),
    thing("name-font", "Name font", Kind::Choice),
    thing("name-effect", "Name effect", Kind::Choice),
    thing("name-color", "Name color", Kind::Colors(2)),
    thing("page-colors", "Page colors", Kind::Colors(2)),
    thing("page-effect", "Page effect", Kind::Choice),
    thing("frame", "Frame", Kind::Worn),
];

const fn thing(word: &'static str, title: &'static str, kind: Kind) -> Thing {
    Thing { word, title, kind }
}

impl Thing {
    pub fn called(word: &str) -> Option<&'static Self> {
        THINGS.iter().find(|thing| thing.word == word)
    }

    /// Whether all friends see it until someone says otherwise.
    pub fn starts_shown(&self) -> bool {
        matches!(self.kind, Kind::Words | Kind::Picture | Kind::Banner) || self.is_look()
    }

    /// Whether it can be a picture of their own.
    pub fn takes_picture(&self) -> bool {
        matches!(self.kind, Kind::Picture | Kind::Banner | Kind::Worn)
    }

    /// Whether it only changes how the rest looks.
    pub fn is_look(&self) -> bool {
        use Kind::{Choice, Colors, Line, Worn};
        matches!(self.kind, Line | Choice | Worn | Colors(_))
    }

    /// What was typed as it will be kept, or what's wrong with it.
    pub fn good(&self, typed: &str) -> Result<String, String> {
        let text = typed.trim();
        if text.is_empty() {
            return Err("There's nothing there to save.".to_string());
        }
        if text
            .chars()
            .any(|letter| letter.is_control() && letter != '\n')
        {
            return Err("That has something in it people can't read.".to_string());
        }
        match self.kind {
            Kind::Words => short(text, LONGEST_WORDS),
            Kind::Account => short(text.trim_start_matches('@'), LONGEST_ACCOUNT),
            Kind::Line if text.contains('\n') => Err("That has to be one line.".to_string()),
            Kind::Line => short(text, LONGEST_LINE),
            Kind::Choice | Kind::Worn | Kind::Banner => choice(text),
            Kind::Colors(most) => colors(text, most),
            Kind::Zone => zone(text),
            Kind::Birthday => birthday(text),
            Kind::Place => Err("A location has to be a real place.".to_string()),
            Kind::Picture => Err("A picture has to be a file.".to_string()),
        }
    }
}

fn short(text: &str, longest: usize) -> Result<String, String> {
    match text.chars().count() {
        0 => Err("There's nothing there to save.".to_string()),
        long if long > longest => Err(format!("That's too long: {longest} characters at most.")),
        _ => Ok(text.to_string()),
    }
}

// Never a dot: with one it's a picture.
fn choice(typed: &str) -> Result<String, String> {
    let name = typed.to_lowercase();
    let good = name.len() <= LONGEST_CHOICE
        && name.starts_with(|first: char| first.is_ascii_lowercase())
        && name
            .bytes()
            .all(|one| one.is_ascii_lowercase() || one.is_ascii_digit() || one == b'-');
    match good {
        true => Ok(name),
        false => Err("That isn't a name from Bombers' set.".to_string()),
    }
}

fn colors(typed: &str, most: usize) -> Result<String, String> {
    let colors = typed.to_lowercase();
    let colors: Vec<&str> = colors.split_whitespace().collect();
    let good = |color: &&str| {
        let digits = color.strip_prefix('#').unwrap_or_default();
        digits.len() == 6 && digits.bytes().all(|one| one.is_ascii_hexdigit())
    };
    match (1..=most).contains(&colors.len()) && colors.iter().all(good) {
        true => Ok(colors.join(" ")),
        false => Err(format!("Up to {most} colors, like #7aa2f7 #bb9af7.")),
    }
}

/// A time zone as the world names it, like Asia/Tokyo.
fn zone(typed: &str) -> Result<String, String> {
    let named = TimeZone::get(typed).ok();
    let named = named.and_then(|zone| zone.iana_name().map(str::to_string));
    named.ok_or_else(|| "A time zone looks like Asia/Tokyo or America/New_York.".to_string())
}

// As much of it as someone wants to say, the same shapes today's app keeps.
fn birthday(typed: &str) -> Result<String, String> {
    let digits = typed.chars().all(|c| c.is_ascii_digit() || c == '-');
    let parts: Vec<&str> = typed.split('-').collect();
    let sizes: Vec<usize> = parts.iter().map(|part| part.len()).collect();
    let number = |place: usize| parts[place].parse::<i16>().unwrap_or(0);
    // A leap year, so February 29th is a day without one.
    let day = |year, month, day| Date::new(year, month as i8, day as i8).is_ok();
    let real = digits
        && match sizes[..] {
            [4, 2, 2] => number(0) > 0 && day(number(0), number(1), number(2)),
            [2, 2] => day(2000, number(0), number(1)),
            [4, 2] => number(0) > 0 && day(2000, number(1), 1),
            [4] => number(0) > 0,
            [2] => day(2000, number(0), 1),
            _ => false,
        };
    match real {
        true => Ok(typed.to_string()),
        false => Err("A birthday looks like 1999-03-14, or 03-14 without the year.".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good(word: &str, typed: &str) -> Result<String, String> {
        Thing::called(word).unwrap().good(typed)
    }

    #[test]
    fn birthdays_are_real_days_or_part_of_one() {
        for real in ["1999-03-14", "2000-02-29", "02-29", "1999-03", "1999", "03"] {
            assert_eq!(good(BIRTHDAY, real).unwrap(), real);
        }
        for bad in [
            "2023-02-29",
            "02-30",
            "13",
            "0000",
            "3-14",
            "14/03",
            "soon",
            "-",
            "--",
        ] {
            assert!(good(BIRTHDAY, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn zones_are_ones_the_world_knows() {
        assert_eq!(good(TIMEZONE, "asia/tokyo").unwrap(), "Asia/Tokyo");
        assert!(good(TIMEZONE, "Termina/Clock_Town").is_err());
    }

    #[test]
    fn a_look_is_only_names_and_colors() {
        assert_eq!(good("nameplate", " Clover-2 ").unwrap(), "clover-2");
        assert_eq!(good("name-color", "#7AA2F7").unwrap(), "#7aa2f7");
        let two = "#7aa2f7 #bb9af7";
        for word in ["page-colors", "name-color"] {
            assert_eq!(good(word, two).unwrap(), two);
        }
        assert_eq!(good(BANNER, "tide").unwrap(), "tide");
        assert_eq!(good("page-colors", "#7aa2f7").unwrap(), "#7aa2f7");
        assert!(good("bubble", &"x".repeat(60)).is_ok());
        for (word, bad) in [
            ("nameplate", "01ABC.png"),
            ("nameplate", "../clover"),
            ("frame", "<b>neon"),
            ("name-effect", ""),
            ("page-effect", "2-stars"),
            ("name-font", "https://bad"),
            ("name-color", "red"),
            ("name-color", "#7aa2f"),
            ("page-colors", "#7aa2f7 #bb9af7 #000000"),
            ("page-colors", "url(bad)"),
            ("bubble", "two\nlines"),
            ("bubble", &"x".repeat(61)),
        ] {
            assert!(good(word, bad).is_err(), "{word} {bad}");
        }
        for word in ROW {
            assert!(Thing::called(word).unwrap().is_look());
        }
    }

    #[test]
    fn words_and_accounts_have_an_end() {
        assert_eq!(good("twitch", " @anju ").unwrap(), "anju");
        assert_eq!(good(ABOUT, "Inn\nkeeper").unwrap(), "Inn\nkeeper");
        for (word, bad) in [
            (ABOUT, "  ".to_string()),
            (ABOUT, "a\u{1b}[2J".to_string()),
            (ABOUT, "x".repeat(501)),
            ("steam", "@".to_string()),
            ("steam", "x".repeat(101)),
            (LOCATION, "Clock Town".to_string()),
            (PICTURE, "01ABC.png".to_string()),
        ] {
            assert!(good(word, &bad).is_err(), "{word} {bad}");
        }
    }
}
