//! Passing files straight to a friend, typed. The `cup` that is on does it, and these only
//! ask it and watch.

use std::collections::HashMap;
use std::path::{PathBuf, absolute};

use anyhow::{Context, Result, bail};
use shared::{Between, Direct, DirectWith, News, Passes, Passing, new_secret, size};

use crate::Cup;
use crate::local::{Answer, Ask, Screen};

const HOW: &str = "Type cup p2p and a friend's name. They type yours.";

impl Cup {
    /// Who is there, and what goes.
    pub async fn p2p(&self) -> Result<String> {
        let all = self.direct(Direct::List).await?;
        if all.is_empty() {
            return Ok(format!("You aren't connected with anyone. {HOW}"));
        }
        let mut page = Vec::new();
        for with in &all {
            let name = self.name_of(&with.friend).await?;
            page.push(match with.now {
                Between::There => format!("{name} waits for you. Type cup p2p {name}"),
                Between::Waiting => format!("{name}: waiting for them"),
                Between::Open => format!("{name}: connected"),
                Between::NoWay => format!("{name}: {}", no_way(&name)),
            });
            page.extend(with.files.iter().map(|file| format!("  {}", line(file))));
        }
        Ok(page.join("\n"))
    }

    /// Returns once both are there. `tell` hears what to do until then.
    pub async fn p2p_with(&self, name: &str, tell: &(dyn Fn(&str) + Sync)) -> Result<String> {
        let friend = self.friend(name).await?;
        let you = match self.through(Ask::Who).await? {
            Answer::On { name, .. } => name,
            other => bail!("cup answered something odd: {other:?}"),
        };
        let folder = dirs::download_dir().or_else(dirs::home_dir);
        let folder = folder.context("There's no folder to save files in.")?;
        let id = &friend.id;
        let name = friend.name.as_str();
        let connected =
            format!("You and {name} are connected. Send something with cup send and a file.");

        let (mut screen, before) = self.screen().await?;
        // What it hears next may be from before this.
        let mut joined = is(&before, id).is_some_and(can_send);
        let friend = id.clone();
        let after = self.direct(Direct::Join { friend, folder }).await?;
        if is(&after, id) == Some(Between::Open) {
            return Ok(connected);
        }
        tell(&format!(
            "Waiting for {name}. They type: cup p2p {you}\nYou can close this, cup goes on waiting."
        ));
        loop {
            match is(&next(&mut screen).await?, id) {
                Some(Between::Open) => return Ok(connected),
                Some(Between::Waiting) => joined = true,
                Some(Between::NoWay) if joined => bail!("{}", no_way(name)),
                None if joined => bail!("It was closed."),
                _ => {}
            }
        }
    }

    /// Without a name it's over with everyone.
    pub async fn p2p_stop(&self, name: &str) -> Result<String> {
        let all = self.direct(Direct::List).await?;
        let mut mine = all.into_iter().filter(|with| with.now != Between::There);
        if name.trim().is_empty() {
            let mut stopped = false;
            for with in mine {
                let friend = with.friend;
                self.direct(Direct::Leave { friend }).await?;
                stopped = true;
            }
            return Ok(match stopped {
                true => "You aren't connected with anyone any more.".to_string(),
                false => "You weren't connected with anyone.".to_string(),
            });
        }
        let friend = self.friend(name).await?;
        if !mine.any(|with| with.friend == friend.id) {
            bail!("You weren't connected with {}.", friend.name);
        }
        let leave = Direct::Leave { friend: friend.id };
        self.direct(leave).await?;
        Ok(format!(
            "You aren't connected with {} any more.",
            friend.name
        ))
    }

    /// Returns once they are all there. `tell` hears how it goes.
    pub async fn send(
        &self,
        files: &[PathBuf],
        to: Option<&str>,
        tell: &(dyn Fn(&str) + Sync),
    ) -> Result<String> {
        let all = self.direct(Direct::List).await?;
        let mut can = all.iter().filter(|with| can_send(with.now));
        let friend = match (to, can.next(), can.next()) {
            (Some(name), _, _) => self.friend(name).await?.id,
            (None, None, _) => bail!("You aren't connected with anyone. {HOW}"),
            (None, Some(with), None) => with.friend.clone(),
            (None, Some(_), Some(_)) => {
                bail!("You're connected with more than one. Add --to and a name.")
            }
        };
        let name = self.name_of(&friend).await?;
        let (mut screen, _) = self.screen().await?;
        let mut marks = Vec::new();
        for file in files {
            let mark = new_secret()?;
            let send = Direct::Send {
                friend: friend.clone(),
                mark: mark.clone(),
                file: absolute(file)?,
            };
            self.direct(send).await?;
            marks.push(mark);
        }
        let mut seen: HashMap<String, Passing> = HashMap::new();
        loop {
            let all = next(&mut screen).await?;
            let with = all.iter().find(|with| with.friend == friend);
            for file in with.iter().flat_map(|with| &with.files) {
                if marks.contains(&file.mark) {
                    seen.insert(file.mark.clone(), file.clone());
                }
            }
            // Until then it may be from before they were sent.
            if seen.len() < marks.len() {
                continue;
            }
            let Some(goes) = seen.values().find(|file| !file.now.is_over()) else {
                return over(&seen, &name);
            };
            match with.filter(|with| can_send(with.now)) {
                Some(with) if with.files.iter().any(|file| file.mark == goes.mark) => {
                    tell(&line(goes));
                }
                Some(_) => bail!("{} was stopped.", goes.name),
                None => bail!("It was closed before all of it was there."),
            }
        }
    }

    async fn direct(&self, what: Direct) -> Result<Vec<DirectWith>> {
        match self.through(Ask::Direct(what)).await? {
            Answer::Direct(all) => Ok(all),
            other => bail!("cup answered something odd: {other:?}"),
        }
    }

    /// And how it is now. All that it hears later is from after this.
    async fn screen(&self) -> Result<(Screen, Vec<DirectWith>)> {
        let screen = Screen::open(&self.home).await?;
        let mut screen = screen.context("cup is off. Type cup on first.")?;
        let now = next(&mut screen).await?;
        Ok((screen, now))
    }

    async fn name_of(&self, id: &str) -> Result<String> {
        let friends = self.friends().await?;
        let mut all = friends.online.into_iter().chain(friends.offline);
        let friend = all.find(|friend| friend.id == id);
        Ok(friend.map_or("Somebody".to_string(), |friend| friend.name))
    }
}

async fn next(screen: &mut Screen) -> Result<Vec<DirectWith>> {
    loop {
        match screen.hear().await? {
            Some(News::Direct { with }) => return Ok(with),
            Some(_) => {}
            None => bail!("cup was turned off."),
        }
    }
}

fn is(all: &[DirectWith], friend: &str) -> Option<Between> {
    let with = all.iter().find(|with| with.friend == friend);
    with.map(|with| with.now)
}

fn can_send(now: Between) -> bool {
    matches!(now, Between::Waiting | Between::Open)
}

fn over(files: &HashMap<String, Passing>, name: &str) -> Result<String> {
    let failed = files.values().filter(|file| file.now == Passes::Failed);
    let failed: Vec<String> = failed.map(line).collect();
    match failed.is_empty() {
        true => Ok(format!("{name} has it.")),
        false => bail!("{}", failed.join("\n")),
    }
}

fn no_way(name: &str) -> String {
    format!("There's no way straight to {name} from here. One of the two routers is too strict.")
}

fn line(file: &Passing) -> String {
    let name = &file.name;
    match file.now {
        Passes::Waits => format!("{name}: waiting"),
        Passes::Goes => {
            let percent = file.here.saturating_mul(100) / file.size.max(1);
            format!(
                "{name}: {} of {} ({percent}%)",
                size(file.here),
                size(file.size)
            )
        }
        Passes::Done => match &file.place {
            Some(place) => format!("{name}: saved as {}", place.display()),
            None => format!("{name}: they have it"),
        },
        Passes::Failed => {
            let why = file.why.as_deref().unwrap_or("It didn't work.");
            format!("{name}: {why}")
        }
    }
}
