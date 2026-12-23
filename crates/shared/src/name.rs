const SHORTEST: usize = 3;
const LONGEST: usize = 32;

/// The name as it will be kept, or what's wrong with it. Two people can have the
/// same one: friends are added by code, never by name.
pub fn good_name(typed: &str) -> Result<String, &'static str> {
    let name = typed.trim();
    if !(SHORTEST..=LONGEST).contains(&name.chars().count()) {
        return Err("A name has 3 to 32 characters.");
    }
    if name.chars().any(char::is_control) || !name.chars().any(char::is_alphanumeric) {
        return Err("A name needs letters or numbers people can read.");
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_people_can_read_are_good() {
        assert_eq!(good_name("  Anju Inn\r\n").unwrap(), "Anju Inn");
        assert_eq!(good_name("ちはる").unwrap(), "ちはる");
        assert!(good_name(&"x".repeat(32)).is_ok());

        for bad in ["", "  a  ", "An\nju", "...", &"x".repeat(33)] {
            assert!(good_name(bad).is_err(), "{bad:?}");
        }
    }
}
