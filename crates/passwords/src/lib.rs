//! The computer's own password store. Everything here goes through it one at a time.

mod turn;

use anyhow::{Context, Result, bail};
use keyring::{Entry, Error};

use turn::Turn;

/// None when nothing is kept there.
pub fn load(program: &str, name: &str) -> Result<Option<String>> {
    let _turn = Turn::wait();
    match entry(program, name)?.get_password() {
        Ok(kept) => Ok(Some(kept)),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(error).context("this computer's password store can't be read"),
    }
}

pub fn save(program: &str, name: &str, kept: &str) -> Result<()> {
    let _turn = Turn::wait();
    let saved = entry(program, name)?.set_password(kept);
    saved.context("this computer's password store didn't take it")
}

fn entry(program: &str, name: &str) -> Result<Entry> {
    if let Err(error) = Entry::store_status() {
        bail!("this computer's password store can't be used: {error}");
    }
    Ok(Entry::new(program, name)?)
}
