use anyhow::Result;
use shared::{Edit, Group, good_group};

use crate::Cup;
use crate::profile::settled;

impl Cup {
    /// Your groups, to read in a terminal.
    pub async fn groups(&self) -> Result<String> {
        let groups = self.mine().await?.groups;
        if groups.is_empty() {
            let how = "No groups yet. Type cup group, a name for it, and your friends' names.";
            return Ok(how.to_string());
        }
        let groups: Vec<String> = groups.iter().map(line).collect();
        Ok(groups.join("\n"))
    }

    /// Puts friends in a group, and makes it when it isn't there.
    pub async fn join(&self, group: &str, names: &[String]) -> Result<String> {
        let group = good_group(group).map_err(anyhow::Error::msg)?;
        let friends = self.ids(names).await?;
        let join = Edit::Join {
            group: group.clone(),
            friends,
        };
        settled(self.edit(join).await?)?;
        self.group(&group).await
    }

    /// Takes friends out of a group, or the whole group away when nobody is named.
    pub async fn leave(&self, group: &str, names: &[String]) -> Result<String> {
        let group = group.trim().to_string();
        if names.is_empty() {
            let drop = Edit::Drop {
                group: group.clone(),
            };
            settled(self.edit(drop).await?)?;
            return Ok(format!(
                "{group} is gone. Nobody sees what you only showed that group."
            ));
        }
        let friends = self.ids(names).await?;
        let leave = Edit::Leave {
            group: group.clone(),
            friends,
        };
        settled(self.edit(leave).await?)?;
        self.group(&group).await
    }

    async fn ids(&self, names: &[String]) -> Result<Vec<String>> {
        let mut ids = Vec::new();
        for name in names {
            ids.push(self.friend(name).await?.id);
        }
        Ok(ids)
    }

    async fn group(&self, name: &str) -> Result<String> {
        let groups = self.mine().await?.groups;
        let mut named = groups
            .iter()
            .filter(|one| one.name.eq_ignore_ascii_case(name));
        Ok(named.next().map(line).unwrap_or_default())
    }
}

fn line(group: &Group) -> String {
    let friends: Vec<&str> = group.friends.iter().map(|one| one.name.as_str()).collect();
    match friends[..] {
        [] => format!("{}: nobody yet", group.name),
        _ => format!("{}: {}", group.name, friends.join(", ")),
    }
}

pub(crate) fn list<T: AsRef<str>>(all: &[T], last: &str) -> String {
    let all: Vec<&str> = all.iter().map(AsRef::as_ref).collect();
    match all[..] {
        [] => String::new(),
        [one] => one.to_string(),
        [ref most @ .., end] => format!("{} {last} {end}", most.join(", ")),
    }
}
