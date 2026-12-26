use anyhow::Result;
use shared::good_name;

use crate::Cup;
use crate::on::Guest;

/// Asks someone new what they want to be called, until it's a name.
pub(crate) async fn pick_name(guest: &impl Guest, suggested: Option<&str>) -> Result<String> {
    let mut why = None;
    loop {
        let typed = guest.name(suggested, why).await?;
        match good_name(typed.as_deref().or(suggested).unwrap_or_default()) {
            Ok(name) => return Ok(name),
            Err(wrong) => why = Some(wrong),
        }
    }
}

/// Whoever typed `cup on`.
pub(crate) struct Typed<'a>(pub &'a Cup);

impl Guest for Typed<'_> {
    fn browser(&self, page: &str) {
        println!("Sign in with Discord in your browser. If it didn't open, go to:\n{page}");
    }

    async fn name(&self, suggested: Option<&str>, why: Option<&str>) -> Result<Option<String>> {
        if let Some(why) = why {
            println!("{why}");
        }
        let question = match suggested {
            Some(name) => format!("What do you want to be called? Press Enter for {name}: "),
            None => "What do you want to be called? ".to_string(),
        };
        let typed = self.0.question(question).await?;
        Ok(Some(typed).filter(|typed| !typed.trim().is_empty()))
    }
}
