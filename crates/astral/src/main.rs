use std::io::{Write, stdin, stdout};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use astral::{
    Astral, Places, Seal, Settings, Source, Store, Wanted, hand_over, keep_calls, keep_finding,
    keep_lobbies, keep_news, keep_tidy, pictures_bucket, serve,
};
use tokio::net::{TcpListener, UdpSocket};

#[tokio::main]
async fn main() -> Result<()> {
    let mut words = std::env::args().skip(1);
    match words.next().as_deref() {
        None => run().await,
        Some("owner") => owner(&words.collect::<String>()).await,
        Some("messages") => messages(Wanted::read(words)?).await,
        Some("messages-key") => {
            here()?.takes_key(&key()?).await?;
            println!("The key opens the messages here.");
            Ok(())
        }
        Some(other) => bail!("astral doesn't know {other}"),
    }
}

/// Typed on the VPS, because only who has that can say whose Astral this is.
async fn owner(code: &str) -> Result<()> {
    match here()?.make_owner(code).await? {
        Some(owner) => println!("{} is the owner now, and picks the admins.", owner.name),
        None => bail!("Nobody has that friend code. Nothing changed."),
    }
    Ok(())
}

fn here() -> Result<Store> {
    let data = PathBuf::from(std::env::var("ASTRAL_DATA").context("ASTRAL_DATA is missing")?);
    if !data.join("astral.db").exists() {
        bail!("There is no Astral in {}.", data.display());
    }
    Store::open(&data)
}

fn key() -> Result<Arc<Seal>> {
    let key = std::env::var("MESSAGES_KEY").context("MESSAGES_KEY is missing")?;
    Ok(Arc::new(Seal::new(&key)?))
}

/// Typed on the VPS too, as `astral-messages`. What they say only goes in the folder.
async fn messages(wanted: Wanted) -> Result<()> {
    let (store, key, wanted) = (here()?, key()?, Arc::new(wanted));
    let bucket = pictures_bucket(|name| std::env::var(name).ok())?;
    store.takes_key(&key).await?;
    let there = store.wanted(&wanted).await?;
    if there.messages == 0 {
        println!("{} has no messages like that.", there.name);
        return Ok(());
    }
    print!(
        "Messages of {}: {}. Taking them will be written down. Type yes to go on: ",
        there.name, there.messages
    );
    stdout().flush()?;
    let mut answer = String::new();
    stdin().read_line(&mut answer)?;
    if answer.trim() != "yes" {
        println!("Nothing was handed over.");
        return Ok(());
    }
    let folder = std::env::current_dir()?.join("messages");
    let missing = hand_over(&store, bucket.as_ref(), &key, &wanted, &folder).await?;
    for one in missing {
        println!("One is missing. {one}");
    }
    println!(
        "They are in {}. Delete it when it's no longer needed.",
        folder.display()
    );
    Ok(())
}

async fn run() -> Result<()> {
    let settings = Settings::read(|name| std::env::var(name).ok())?;
    let store = Store::open(&settings.data)?;
    let door = TcpListener::bind((Ipv4Addr::LOCALHOST, settings.port)).await?;
    println!("Astral is listening on {}", door.local_addr()?);
    if let Some(port) = settings.finder {
        let finder = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
        tokio::spawn(keep_finding(finder));
    }
    let places = Places::new(settings.data.clone(), Source::default());
    tokio::spawn(places.clone().keep_fresh());
    let mut messages = settings.messages();
    if let Some(seal) = &messages
        && let Err(why) = store.takes_key(seal).await
    {
        // Everything but messages still works.
        eprintln!("This isn't the key for the messages that are here, so there are none: {why:#}");
        messages = None;
    }
    let astral = Astral::new(store, places, settings.discord()?)
        .with_messages(messages)
        .with_bucket(settings.pictures()?)
        .with_library(settings.library()?)
        .with_finder(settings.finder)
        .with_site(settings.site()?);
    let astral = Arc::new(astral);
    tokio::spawn(keep_tidy(astral.clone()));
    tokio::spawn(keep_lobbies(astral.clone()));
    tokio::spawn(keep_calls(astral.clone()));
    tokio::spawn(keep_news(astral.clone()));
    serve(door, astral).await
}
