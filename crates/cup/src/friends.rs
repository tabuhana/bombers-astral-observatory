use std::fmt::Write;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use shared::{Change, Changed, Friends, Other, Status};

use crate::Cup;
use crate::local::{Answer, Ask, ask};
use crate::status::{said, seen};

/// What can be done with someone, by their name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Accept,
    Decline,
    Remove,
    Block,
    Unblock,
}

impl Cup {
    pub async fn friends(&self) -> Result<Friends> {
        match self.through(Ask::Friends).await? {
            Answer::Friends(friends) => Ok(friends),
            other => bail!("cup answered something odd: {other:?}"),
        }
    }

    pub async fn change(&self, change: Change) -> Result<Changed> {
        match self.through(Ask::Change(change)).await? {
            Answer::Changed(changed) => Ok(changed),
            other => bail!("cup answered something odd: {other:?}"),
        }
    }

    /// Asks someone to be friends. Says how it went.
    pub async fn add(&self, code: &str) -> Result<String> {
        let code = code.to_string();
        Ok(match self.change(Change::Add { code }).await? {
            Changed::Asked { name } => format!("You asked {name} to be your friend."),
            Changed::Friends { name } => format!("You and {name} are friends."),
            Changed::Already { name } => format!("You and {name} are friends already."),
            Changed::Blocked { name } => {
                bail!("You blocked {name}. Type cup unblock {name} first.")
            }
            Changed::YourOwn => bail!("That's your own code. Give it to a friend."),
            _ => bail!("Nobody has that code."),
        })
    }

    /// Says how it went.
    pub async fn act(&self, act: Act, name: &str) -> Result<String> {
        let friends = self.friends().await?;
        let who = self
            .pick(act.on(friends), name, act.nobody(name.trim()))
            .await?;
        match self.change(act.change(who.id)).await? {
            Changed::Done => {
                if matches!(act, Act::Remove | Act::Block) {
                    self.forget_seen()?;
                }
                Ok(act.said(&who.name))
            }
            _ => bail!("{}", act.nobody(&who.name)),
        }
    }

    pub(crate) async fn friend(&self, name: &str) -> Result<Other> {
        let Friends {
            online, offline, ..
        } = self.friends().await?;
        let nobody = format!("You have no friend called {}.", name.trim());
        self.pick([online, offline].concat(), name, nobody).await
    }

    pub(crate) async fn pick(&self, from: Vec<Other>, name: &str, nobody: String) -> Result<Other> {
        let wanted = name.trim().to_lowercase();
        let mut named: Vec<Other> = from
            .into_iter()
            .filter(|other| other.name.to_lowercase() == wanted)
            .collect();
        let place = match named.len() {
            0 => bail!("{nobody}"),
            1 => 0,
            many => {
                let mut question = String::new();
                for (place, other) in named.iter().enumerate() {
                    let (name, since) = (&other.name, ago(other.since));
                    writeln!(question, "{}. {name}, since {since}", place + 1)?;
                }
                write!(question, "Which one? ")?;
                let typed = self.question(question).await?;
                match typed.trim().parse::<usize>() {
                    Ok(place) if (1..=many).contains(&place) => place - 1,
                    _ => bail!("That isn't one of them. Nothing changed."),
                }
            }
        };
        Ok(named.swap_remove(place))
    }

    /// By way of the `cup` that is on, because only that one connects.
    pub(crate) async fn through(&self, what: Ask) -> Result<Answer> {
        match ask(&self.home, &what).await? {
            Some(Answer::Trouble(why)) => bail!("{why}"),
            Some(answer) => Ok(answer),
            None if ask(&self.home, &Ask::Who).await?.is_some() => {
                bail!("The cup that's on is an older one. Type cup off, then cup on.")
            }
            None => bail!("cup is off. Type cup on first."),
        }
    }
}

impl Act {
    fn on(self, friends: Friends) -> Vec<Other> {
        let Friends {
            online,
            offline,
            asking,
            asked,
            blocked,
            ..
        } = friends;
        match self {
            Self::Accept | Self::Decline => asking,
            Self::Remove => [online, offline, asked].concat(),
            Self::Block => [online, offline, asked, asking].concat(),
            Self::Unblock => blocked,
        }
    }

    fn change(self, id: String) -> Change {
        match self {
            Self::Accept => Change::Accept { id },
            Self::Decline => Change::Decline { id },
            Self::Remove => Change::Remove { id },
            Self::Block => Change::Block { id },
            Self::Unblock => Change::Unblock { id },
        }
    }

    fn said(self, name: &str) -> String {
        match self {
            Self::Accept => format!("You and {name} are friends."),
            Self::Decline => format!("You said no to {name}."),
            Self::Remove => format!("{name} is off your list."),
            Self::Block => format!("{name} is blocked. They aren't told."),
            Self::Unblock => format!("{name} isn't blocked anymore."),
        }
    }

    fn nobody(self, name: &str) -> String {
        match self {
            Self::Accept | Self::Decline => format!("Nobody called {name} is asking."),
            Self::Remove | Self::Block => format!("Nobody called {name} is on your list."),
            Self::Unblock => format!("You haven't blocked anyone called {name}."),
        }
    }
}

/// The whole list, to read in a terminal.
pub fn page(friends: &Friends) -> String {
    let lists = [
        ("Online", &friends.online),
        ("Offline", &friends.offline),
        ("Want to be your friend", &friends.asking),
        ("You asked", &friends.asked),
        ("Blocked", &friends.blocked),
    ];
    let mut page = String::new();
    for (title, others) in lists.into_iter().filter(|(_, others)| !others.is_empty()) {
        page += &format!("{title}\n");
        for other in others {
            page += &match other.status {
                None | Some(Status::Online) => format!("  {}\n", other.name),
                Some(status) => format!("  {} ({})\n", other.name, said(status)),
            };
        }
    }
    if !friends.asking.is_empty() {
        page += "\nType cup accept or cup decline, and their name.\n";
    }
    if page.is_empty() {
        page = format!(
            "Nobody yet. Give a friend your code, or type cup add and theirs.\nYour code is {}\n",
            friends.code
        );
    }
    // Set once and forgotten, it would look like nobody ever saw them.
    if friends.status != Status::Online {
        page += &format!("\n{}\n", seen(friends.status));
    }
    page.trim_end().to_string()
}

fn ago(since: i64) -> String {
    let then = UNIX_EPOCH + Duration::from_secs(since.max(0) as u64);
    let seconds = SystemTime::now()
        .duration_since(then)
        .unwrap_or_default()
        .as_secs();
    let (many, what) = match seconds {
        0..60 => return "just now".to_string(),
        60..3600 => (seconds / 60, "minute"),
        3600..86400 => (seconds / 3600, "hour"),
        _ => (seconds / 86400, "day"),
    };
    let s = if many == 1 { "" } else { "s" };
    format!("{many} {what}{s} ago")
}
