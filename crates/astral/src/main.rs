use std::io::{Write, stdin, stdout};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use astral::old::{Copy, Old, bring};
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
        Some("old") => old(words.next().as_deref() == Some("look")).await,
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

fn data() -> Result<PathBuf> {
    let data = std::env::var("ASTRAL_DATA").context("ASTRAL_DATA is missing")?;
    Ok(data.into())
}

fn here() -> Result<Store> {
    let data = data()?;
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

/// Brings what is new on today's server. Only looking does it to a copy that is deleted
/// after, and no picture goes anywhere.
async fn old(look: bool) -> Result<()> {
    let folder = std::env::var("OLD_PICTURES").context("OLD_PICTURES is missing")?;
    let folder = Path::new(&folder);
    if !folder.is_dir() {
        bail!("There are no pictures in {}.", folder.display());
    }
    let (store, seal) = (here()?, key()?);
    store.takes_key(&seal).await?;
    let old = Old::read(store.old_before().await?.upto)?;
    if look {
        let beside = tempfile::tempdir_in(data()?)?;
        store.copied_to(&beside.path().join("astral.db")).await?;
        let copy = Copy {
            store: &Store::open(beside.path())?,
            seal: &seal,
            bucket: None,
            folder,
        };
        print!("{}", bring(&copy, old).await?.0);
        return Ok(());
    }
    let bucket = pictures_bucket(|name| std::env::var(name).ok())?;
    let copy = Copy {
        store: &store,
        seal: &seal,
        bucket: Some(bucket.as_ref().context("there is no bucket for pictures")?),
        folder,
    };
    let (numbers, came) = bring(&copy, old).await?;
    print!("{numbers}");
    #[cfg(unix)]
    astral::old::say(&data()?, &came).await?;
    #[cfg(not(unix))]
    drop(came);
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
        .with_address(settings.address.clone())
        .with_finder(settings.finder)
        .with_site(settings.site()?);
    let astral = Arc::new(astral);
    tokio::spawn(keep_tidy(astral.clone()));
    tokio::spawn(keep_lobbies(astral.clone()));
    tokio::spawn(keep_calls(astral.clone()));
    tokio::spawn(keep_news(astral.clone()));
    #[cfg(unix)]
    tokio::spawn({
        let (astral, data) = (astral.clone(), settings.data.clone());
        async move {
            if let Err(why) = astral::old::keep_hearing(astral, &data).await {
                eprintln!("nothing is heard of the old server: {why:#}");
            }
        }
    });
    serve(door, astral).await
}
