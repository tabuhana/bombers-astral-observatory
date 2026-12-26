use anyhow::{Context, Result, bail};
use shared::{Decide, Decided, Everyone, Other, Role, size};
use std::collections::BTreeMap;

use crate::Cup;
use crate::local::{Answer, Ask};

const ONLY_ADMINS: &str = "Only admins can do that.";

impl Cup {
    /// Everyone there is, and how much they keep.
    pub async fn everyone(&self) -> Result<String> {
        Ok(page(&self.all().await?))
    }

    pub async fn make_admin(&self, name: &str, is: bool) -> Result<String> {
        let (role, nobody) = match is {
            true => (Role::None, "Nobody to make an admin is called"),
            false => (Role::Admin, "No admin is called"),
        };
        let who = self.one(role, name, nobody).await?;
        let person = who.id;
        self.decide(Decide::Admin { person, is }).await?;
        Ok(match is {
            true => format!("{} is an admin now.", who.name),
            false => format!("{} isn't an admin anymore.", who.name),
        })
    }

    /// How much everyone can keep, or only one when there is a name.
    pub async fn limit(&self, much: &str, name: &str) -> Result<String> {
        let bytes = match much {
            "usual" if !name.is_empty() => None,
            much => Some(bytes(much).context("Type how much, like 2GB or 500MB.")?),
        };
        let much = bytes.map_or_else(|| "what everyone can".to_string(), size);
        let (who, decide) = match bytes {
            Some(bytes) if name.is_empty() => ("Everyone".to_string(), Decide::Limit { bytes }),
            bytes => {
                let nobody = "Nobody with a limit is called";
                let who = self.one(Role::None, name, nobody).await?;
                let person = who.id;
                (who.name, Decide::LimitOf { person, bytes })
            }
        };
        self.decide(decide).await?;
        Ok(format!("{who} can keep {much} now."))
    }

    async fn all(&self) -> Result<Everyone> {
        match self.through(Ask::Everyone).await? {
            Answer::Everyone(everyone) => everyone.context(ONLY_ADMINS),
            other => bail!("cup answered something odd: {other:?}"),
        }
    }

    async fn one(&self, role: Role, name: &str, nobody: &str) -> Result<Other> {
        let people = self.all().await?.people.into_iter();
        let people = people.filter(|someone| someone.role == role);
        let people = people.map(|someone| Other {
            id: someone.id,
            name: someone.name,
            since: someone.joined,
            status: None,
            picture: None,
            look: BTreeMap::new(),
        });
        let nobody = format!("{nobody} {}.", name.trim());
        self.pick(people.collect(), name, nobody).await
    }

    async fn decide(&self, decide: Decide) -> Result<()> {
        match self.through(Ask::Decide(decide)).await? {
            Answer::Decided(Some(Decided::Done)) => Ok(()),
            Answer::Decided(Some(Decided::Gone)) => bail!("They aren't there anymore."),
            Answer::Decided(Some(Decided::OnlyOwner)) => bail!("Only the owner can do that."),
            Answer::Decided(None) => bail!(ONLY_ADMINS),
            other => bail!("cup answered something odd: {other:?}"),
        }
    }
}

fn page(everyone: &Everyone) -> String {
    let mut page = format!("Everyone can keep {}.\n", size(everyone.limit));
    for someone in &everyone.people {
        page += &format!("\n{}: {}", someone.name, size(someone.used));
        page += &match (someone.role, someone.limit) {
            (Role::Owner, _) => ", owner".to_string(),
            (Role::Admin, _) => ", admin".to_string(),
            (Role::None, Some(limit)) => format!(" of {}", size(limit)),
            (Role::None, None) => String::new(),
        };
    }
    page
}

fn bytes(typed: &str) -> Option<u64> {
    let typed = typed.trim().to_lowercase();
    let units = [("gb", 1u64 << 30), ("mb", 1 << 20)];
    units.into_iter().find_map(|(unit, one)| {
        let many: f64 = typed.strip_suffix(unit)?.trim().parse().ok()?;
        (many.is_finite() && many >= 0.0).then_some((many * one as f64) as u64)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_much_can_be_typed_in_any_way() {
        for typed in ["1.5GB", "1.5 gb", "1536MB"] {
            assert_eq!(bytes(typed), Some(1536 << 20), "{typed}");
        }
        for bad in ["", "GB", "2", "-1GB", "infGB", "nangb", "2TB"] {
            assert_eq!(bytes(bad), None, "{bad}");
        }
    }
}
