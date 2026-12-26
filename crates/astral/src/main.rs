use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use astral::{Astral, Places, Settings, Source, Store, keep_lobbies, keep_news, keep_tidy, serve};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<()> {
    let mut words = std::env::args().skip(1);
    match words.next().as_deref() {
        None => run().await,
        Some("owner") => owner(&words.collect::<String>()).await,
        Some(other) => bail!("astral doesn't know {other}"),
    }
}

/// Typed on the VPS, because only who has that can say whose Astral this is.
async fn owner(code: &str) -> Result<()> {
    let data = PathBuf::from(std::env::var("ASTRAL_DATA").context("ASTRAL_DATA is missing")?);
    if !data.join("astral.db").exists() {
        bail!("There is no Astral in {}.", data.display());
    }
    match Store::open(&data)?.make_owner(code).await? {
        Some(owner) => println!("{} is the owner now, and picks the admins.", owner.name),
        None => bail!("Nobody has that friend code. Nothing changed."),
    }
    Ok(())
}

async fn run() -> Result<()> {
    let settings = Settings::read(|name| std::env::var(name).ok())?;
    let store = Store::open(&settings.data)?;
    let door = TcpListener::bind((Ipv4Addr::LOCALHOST, settings.port)).await?;
    println!("Astral is listening on {}", door.local_addr()?);
    let places = Places::new(settings.data.clone(), Source::default());
    tokio::spawn(places.clone().keep_fresh());
    let astral = Astral::new(store, places, settings.discord()?)
        .with_bucket(settings.pictures()?)
        .with_library(settings.library()?);
    let astral = Arc::new(astral);
    tokio::spawn(keep_tidy(astral.clone()));
    tokio::spawn(keep_lobbies(astral.clone()));
    tokio::spawn(keep_news(astral.clone()));
    serve(door, astral).await
}
