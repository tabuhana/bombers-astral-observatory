//! Gives Astral a theme from this computer, and first the pictures of it that aren't there.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use reqwest::StatusCode;
use shared::{THEMES, ThemeChange, ThemeChanged, Uploaded, WORN, Wallpaper, fingerprint};
use tokio::fs;

use crate::astral::{Astral, WAIT_FOR_PICTURE, under};
use crate::pictures::good_file;

/// Astral takes less than this. Anything bigger isn't even read.
const LARGEST: u64 = 4 * 1024 * 1024;
// Once for the pictures, and once more when one of them wasn't taken.
const TRIES: usize = 4;

/// One of the two copies.
struct Copy {
    which: &'static str,
    mark: String,
    bytes: Vec<u8>,
}

impl Astral {
    /// None while Astral can't keep themes. A picture that Astral doesn't take never holds
    /// up its theme.
    pub async fn change_theme(&self, given: ThemeChange<PathBuf>) -> Result<Option<ThemeChanged>> {
        let mut why = None;
        let (change, copies) = match copies(&given).await {
            Ok(copies) => (marked(given, &copies), copies),
            Err(error) => {
                why = Some(format!("{error:#}"));
                (without_picture(given), Vec::new())
            }
        };
        let mut change = change;
        for _ in 0..TRIES {
            let asked = self.http.post(self.at(THEMES)?).json(&change);
            let changed = self.unless(StatusCode::SERVICE_UNAVAILABLE, asked).await?;
            match changed {
                Some(ThemeChanged::Send { missing }) => {
                    if let Some(no) = self.send_copies(&change, &copies, &missing).await? {
                        why = Some(no);
                        change = without_picture(change);
                    }
                }
                Some(ThemeChanged::Done { now, .. }) => {
                    return Ok(Some(ThemeChanged::Done { now, why }));
                }
                changed => return Ok(changed),
            }
        }
        bail!("Astral keeps asking for the same wallpaper")
    }

    /// Why one isn't taken, in words to show.
    async fn send_copies(
        &self,
        change: &ThemeChange,
        copies: &[Copy],
        missing: &[String],
    ) -> Result<Option<String>> {
        let key = match change {
            ThemeChange::Keep { key, .. } => key,
            _ => WORN,
        };
        for copy in copies.iter().filter(|copy| missing.contains(&copy.mark)) {
            let to = under(self.at(THEMES)?, &[key, copy.which, &copy.mark]);
            let put = self.http.put(to).timeout(WAIT_FOR_PICTURE);
            match self.send(put.body(copy.bytes.clone())).await? {
                Uploaded::Done { .. } => {}
                Uploaded::Wrong { why } => return Ok(Some(why)),
            }
        }
        Ok(None)
    }
}

async fn copies(given: &ThemeChange<PathBuf>) -> Result<Vec<Copy>> {
    let (ThemeChange::Keep { wallpaper, .. } | ThemeChange::Wear { wallpaper, .. }) = given else {
        return Ok(Vec::new());
    };
    let Wallpaper::There { small, large } = wallpaper else {
        return Ok(Vec::new());
    };
    Ok(vec![
        copy("small", small).await?,
        copy("large", large).await?,
    ])
}

async fn copy(which: &'static str, file: &Path) -> Result<Copy> {
    good_file(file, LARGEST)?;
    let bytes = fs::read(file).await;
    let bytes = bytes.context("The wallpaper can't be read.")?;
    let mark = fingerprint(&bytes);
    Ok(Copy { which, mark, bytes })
}

/// With what's in the pictures in place of where they are.
fn marked(given: ThemeChange<PathBuf>, copies: &[Copy]) -> ThemeChange {
    with_wallpaper(given, |wallpaper| match (wallpaper, copies) {
        (Wallpaper::There { .. }, [small, large]) => Wallpaper::There {
            small: small.mark.clone(),
            large: large.mark.clone(),
        },
        (Wallpaper::None, _) => Wallpaper::None,
        _ => Wallpaper::NotSent,
    })
}

fn without_picture<Which>(given: ThemeChange<Which>) -> ThemeChange {
    with_wallpaper(given, |_| Wallpaper::NotSent)
}

fn with_wallpaper<Which>(
    given: ThemeChange<Which>,
    other: impl FnOnce(Wallpaper<Which>) -> Wallpaper,
) -> ThemeChange {
    match given {
        ThemeChange::Keep {
            key,
            from,
            words,
            wallpaper,
        } => ThemeChange::Keep {
            key,
            from,
            words,
            wallpaper: other(wallpaper),
        },
        ThemeChange::Wear {
            picked,
            words,
            wallpaper,
        } => ThemeChange::Wear {
            picked,
            words,
            wallpaper: other(wallpaper),
        },
        ThemeChange::Delete { key, from } => ThemeChange::Delete { key, from },
        ThemeChange::Wallpapers { on } => ThemeChange::Wallpapers { on },
    }
}
