use anyhow::Result;
use shared::good_name;

use crate::Cup;

impl Cup {
    /// Asks someone new what they want to be called, until it's a name.
    pub(crate) async fn pick_name(&self, suggested: Option<String>) -> Result<String> {
        let question = match &suggested {
            Some(name) => format!("What do you want to be called? Press Enter for {name}: "),
            None => "What do you want to be called? ".to_string(),
        };
        loop {
            let typed = self.question(question.clone()).await?;
            let picked = match &suggested {
                Some(name) if typed.trim().is_empty() => name,
                _ => &typed,
            };
            match good_name(picked) {
                Ok(name) => return Ok(name),
                Err(why) => println!("{why}"),
            }
        }
    }
}
