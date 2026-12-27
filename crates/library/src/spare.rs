use anyhow::{Context, Result, bail};
use bucket::Bucket;
use shared::{LIST, LibraryKeys, List, Opened, Sealed};

use crate::{Library, Seal, lines, turn};

/// Seals the library with the spare from now on. No Bombers that hears of it takes the key
/// before it again. Without `for_good` it only says what's in there.
pub async fn go_over(
    bucket: Bucket,
    keys: &LibraryKeys,
    spare: Seal,
    for_good: bool,
    say: impl Fn(&str),
) -> Result<bool> {
    if keys.spare != Some(spare.public()) {
        bail!("That isn't the spare that cup knows. Nothing was changed.");
    }
    let _turn = turn()?;
    let library = Library {
        bucket,
        seal: spare,
    };
    let opened = match library.read::<Sealed>(LIST).await? {
        Some(sealed) => sealed.open_with(keys),
        None => Some(Opened {
            by_spare: false,
            list: List::default(),
        }),
    };
    let opened = opened.context("Neither key sealed the library's list. Nothing was changed.")?;
    say("In the library:");
    for line in lines(&opened.list) {
        say(&format!("  {line}"));
    }
    if !for_good {
        return Ok(false);
    }
    // Again after this PC didn't keep the key: that's all there's left to do.
    if !opened.by_spare {
        // Whoever has the other key may have sealed the highest number there is.
        let list = List {
            number: 1,
            ..opened.list
        };
        library.bucket.put(LIST, library.sealed(&list)?).await?;
    }
    Ok(true)
}
