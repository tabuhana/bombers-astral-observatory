use std::fmt::Write;

use anyhow::{Result, bail};
use jiff::Timestamp;
use jiff::civil::Date;
use shared::{
    BIRTHDAY, Edit, Edited, Filled, LOCATION, Mine, Said, Shown, THINGS, TIMEZONE, Theirs, Thing,
};

use crate::Cup;
use crate::groups::list;
use crate::local::{Answer, Ask};

impl Cup {
    pub async fn mine(&self) -> Result<Mine> {
        match self.through(Ask::Mine).await? {
            Answer::Mine(mine) => Ok(mine),
            other => bail!("cup answered something odd: {other:?}"),
        }
    }

    pub(crate) async fn edit(&self, edit: Edit) -> Result<Edited> {
        match self.through(Ask::Edit(edit)).await? {
            Answer::Edited(edited) => Ok(edited),
            other => bail!("cup answered something odd: {other:?}"),
        }
    }

    /// A friend's profile, to read in a terminal.
    pub async fn view(&self, name: &str) -> Result<String> {
        let friend = self.friend(name).await?;
        match self.through(Ask::View(friend.id)).await? {
            Answer::Theirs(Some(theirs)) => Ok(their_page(&theirs)),
            Answer::Theirs(None) => bail!("You and {} aren't friends anymore.", friend.name),
            other => bail!("cup answered something odd: {other:?}"),
        }
    }

    /// Says something about yourself. Says how it went, and who sees it.
    pub async fn fill(&self, thing: &Thing, typed: &str) -> Result<String> {
        if thing.word == LOCATION {
            return self.live(typed).await;
        }
        let text = thing.good(typed).map_err(anyhow::Error::msg)?;
        let what = thing.word.to_string();
        settled(self.edit(Edit::Fill { what, text }).await?)?;
        self.look(thing).await
    }

    /// One thing on your profile, and who sees it.
    pub async fn look(&self, thing: &Thing) -> Result<String> {
        let mine = self.mine().await?;
        let mut things = mine.things.iter();
        let Some(Filled { said, shown }) = things.find(|filled| filled.said.what == thing.word)
        else {
            let (title, word) = (thing.title, thing.word);
            bail!("{title} isn't on your profile. Type cup profile {word} and what to say.");
        };
        let (title, text, who) = (thing.title, shown_as(said), who(shown));
        let mut told = format!("{title}: {text}\nSeen by {who}.");
        if *shown == Shown::default() {
            let word = thing.word;
            write!(told, " Type cup share {word} and a group, or everyone.")?;
        }
        Ok(told)
    }

    pub async fn clear(&self, thing: &Thing) -> Result<String> {
        let what = thing.word.to_string();
        let title = thing.title;
        Ok(match self.edit(Edit::Clear { what }).await? {
            Edited::Done => format!("{title} is off your profile."),
            _ => format!("{title} isn't on your profile."),
        })
    }

    /// Picks who sees something: everyone, nobody, or groups.
    pub async fn share(&self, thing: &Thing, with: &[String]) -> Result<String> {
        let says = |word: &str| with.iter().any(|one| one.eq_ignore_ascii_case(word));
        if (says("everyone") || says("nobody")) && with.len() > 1 {
            bail!("Pick everyone, nobody, or groups.");
        }
        let everyone = says("everyone");
        let groups = match everyone || says("nobody") {
            true => Vec::new(),
            false => with.to_vec(),
        };
        let to = Shown { everyone, groups };
        let what = thing.word.to_string();
        match self.edit(Edit::Show { what, to }).await? {
            Edited::Gone => {
                let word = thing.word;
                bail!("That isn't on your profile yet. Type cup profile {word} and what to say.")
            }
            edited => settled(edited)?,
        }
        self.look(thing).await
    }
}

pub(crate) fn settled(edited: Edited) -> Result<()> {
    match edited {
        Edited::Done => Ok(()),
        Edited::Gone => bail!("There was nothing there to change."),
        Edited::NoGroup { group } => {
            bail!("You have no group called {group}. Type cup group to see them.")
        }
        Edited::NotFriends => bail!("Someone there isn't your friend anymore."),
        Edited::TooMany => bail!("That's as many groups as there can be."),
        Edited::Wrong { why } => bail!("{why}"),
    }
}

/// Your own profile, with who sees what.
pub fn my_page(mine: &Mine) -> String {
    let mut page = format!("{}\n", mine.name);
    for filled in in_order(&mine.things, |filled| &filled.said) {
        let line = line(&filled.said);
        page += &format!("{line}\n    seen by {}\n", who(&filled.shown));
    }
    if mine.things.is_empty() {
        page += "\nNothing on it yet. Try cup profile about, and a few words.\n";
    } else {
        page += "\nWhoever runs Astral can see all of this.\n";
    }
    let missing: Vec<&str> = THINGS
        .iter()
        .map(|thing| thing.word)
        .filter(|word| mine.things.iter().all(|filled| filled.said.what != *word))
        .collect();
    if !missing.is_empty() {
        page += &format!("\nYou can add {}.\n", list(&missing, "or"));
    }
    page.trim_end().to_string()
}

fn their_page(theirs: &Theirs) -> String {
    let mut page = format!("{}\n", theirs.name);
    for said in in_order(&theirs.things, |said| said) {
        page += &format!("{}\n", line(said));
    }
    if theirs.things.is_empty() {
        page += "  Nothing here yet.\n";
    }
    page.trim_end().to_string()
}

/// The way `THINGS` has them, and what a newer Astral added at the end.
fn in_order<T>(things: &[T], said: impl Fn(&T) -> &Said) -> Vec<&T> {
    let mut things: Vec<&T> = things.iter().collect();
    let place = |thing: &T| {
        THINGS
            .iter()
            .position(|known| known.word == said(thing).what)
    };
    things.sort_by_key(|thing| place(thing).unwrap_or(THINGS.len()));
    things
}

fn line(said: &Said) -> String {
    let title = Thing::called(&said.what).map_or(said.what.as_str(), |thing| thing.title);
    let text = shown_as(said).replace('\n', "\n    ");
    format!("  {title}: {text}")
}

fn shown_as(said: &Said) -> String {
    match said.what.as_str() {
        BIRTHDAY => birthday(&said.text).unwrap_or_else(|| said.text.clone()),
        TIMEZONE => match Timestamp::now().in_tz(&said.text) {
            Ok(there) => format!("{} ({} there now)", said.text, there.strftime("%-I:%M %p")),
            Err(_) => said.text.clone(),
        },
        _ => said.text.clone(),
    }
}

fn birthday(kept: &str) -> Option<String> {
    let parts: Vec<&str> = kept.split('-').collect();
    let sizes: Vec<usize> = parts.iter().map(|part| part.len()).collect();
    let date = |year: &str, month: &str, day: &str| {
        Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).ok()
    };
    let (date, how) = match (&parts[..], &sizes[..]) {
        ([year, month, day], _) => (date(year, month, day)?, "%B %-d, %Y"),
        ([month, day], [2, 2]) => (date("2000", month, day)?, "%B %-d"),
        ([year, month], _) => (date(year, month, "1")?, "%B %Y"),
        ([month], [2]) => (date("2000", month, "1")?, "%B"),
        _ => return None,
    };
    Some(date.strftime(how).to_string())
}

fn who(shown: &Shown) -> String {
    match (shown.everyone, &shown.groups[..]) {
        (true, _) => "all your friends".to_string(),
        (false, []) => "none of your friends".to_string(),
        (false, groups) => list(groups, "and"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn birthdays_read_like_dates() {
        for (kept, read) in [
            ("1999-03-14", "March 14, 1999"),
            ("02-29", "February 29"),
            ("1999-03", "March 1999"),
            ("03", "March"),
        ] {
            assert_eq!(birthday(kept).unwrap(), read);
        }
        assert_eq!(birthday("1999"), None);
    }
}
