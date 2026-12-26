use anyhow::{Result, bail};
use shared::{Space, size};

use crate::Cup;
use crate::local::{Answer, Ask};

impl Cup {
    /// How much they keep on Astral, and what takes it.
    pub async fn space(&self) -> Result<String> {
        match self.through(Ask::Space).await? {
            Answer::Space(space) => Ok(page(&space)),
            other => bail!("cup answered something odd: {other:?}"),
        }
    }
}

fn page(space: &Space) -> String {
    let used = size(space.used);
    let mut page = match space.limit {
        Some(limit) => format!("You use {used} of {}.", size(limit)),
        None => format!("You use {used}. Admins have no limit."),
    };
    for thing in &space.things {
        page += &format!("\n  {}: {}", thing.what, size(thing.size));
    }
    page
}
