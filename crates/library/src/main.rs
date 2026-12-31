mod disk;
mod hidden;
mod kept;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};
use library::{Did, New, Signed, Typed, UPDATE_KEY, lines, look};

#[derive(Parser)]
#[command(
    version,
    about = "Puts what everybody gets in Bombers' library, from this PC"
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Put a folder up as a new version, for everybody
    ///
    /// Its manifest.json says what it is, which version, what it needs and what goes out.
    Add {
        folder: PathBuf,
        /// What it is, like weather/outlines. Only for a folder without a manifest
        #[arg(long, requires = "version")]
        thing: Option<String>,
        /// Like 1.0.0. Only for a folder without a manifest
        #[arg(long, requires = "thing")]
        version: Option<String>,
        /// The oldest Bombers it works with. Only for a folder without a manifest
        #[arg(long, requires = "thing")]
        bombers: Option<u32>,
        /// Where its source is, when its licence asks for that
        #[arg(long)]
        source: Option<String>,
        /// Only show what would go up
        #[arg(long)]
        look: bool,
        /// Who puts it up: the session's name
        #[arg(long, required_unless_present = "look")]
        by: Option<String>,
    },
    /// Take back the newest version. The one before it, if any, is the newest again
    Back {
        thing: String,
        /// Who does it: the session's name
        #[arg(long)]
        by: String,
    },
    /// Delete a version for good, only when the user asked for exactly that
    ///
    /// Shows what would go, and what still needs it. Nothing goes without --for-good.
    Delete {
        /// Like game/chess
        thing: String,
        /// Like 6.0.0
        version: String,
        /// Really delete it. It can't be undone
        #[arg(long, requires = "by")]
        for_good: bool,
        /// Who does it: the session's name
        #[arg(long)]
        by: Option<String>,
    },
    /// Put up the Bombers that people with the old one go over to, only when the user said
    /// so for exactly that one
    ///
    /// The user signs it first, with the old Bombers' update key. Its .sig lies beside it.
    Offer {
        /// Like Bombers-27.exe
        #[arg(required_unless_present = "back")]
        program: Option<PathBuf>,
        /// Take back the one that is up
        #[arg(long, conflicts_with = "program", requires = "by")]
        back: bool,
        /// Who does it: the session's name. Without it, it's only checked
        #[arg(long)]
        by: Option<String>,
    },
    /// What's in the library
    List,
    /// What went up, when, and who did it
    Log,
    /// Make this PC's key, once, with a copy to keep somewhere safe. Alone, it shows the
    /// half that goes into cup
    Key {
        /// Where the copy goes, like a file on a USB stick
        copy: Option<PathBuf>,
        /// Take the key from its copy, on a new PC
        #[arg(long, requires = "copy")]
        take: bool,
    },
    /// Make the spare key, straight onto a USB stick. This PC keeps nothing of it
    ///
    /// For the user only. It's for when this PC's key is lost or somebody else has it.
    Spare {
        /// Where it goes: a file on a USB stick, never on a disk of this PC
        copy: PathBuf,
        /// Seal everything with it from now on. Only shows what's in the library, without
        /// --for-good
        #[arg(long = "use")]
        go_over: bool,
        /// Really go over to it. No Bombers takes the key before it again
        #[arg(long, requires = "go_over")]
        for_good: bool,
    },
    /// Let this PC write to the library's bucket. Asks for its key
    Bucket,
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Args::parse().command).await {
        Ok(said) => {
            println!("{said}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<String> {
    match command {
        Command::Add {
            folder,
            thing,
            version,
            bombers,
            source,
            look: only_look,
            by,
        } => {
            let typed = thing.zip(version).map(|(thing, version)| Typed {
                thing,
                version,
                bombers: bombers.unwrap_or_default(),
            });
            let new = New::read(folder, typed, source)?;
            let say = |line: &str| println!("{line}");
            match by.filter(|_| !only_look) {
                Some(by) => kept::library()?.add(new, &by, say).await,
                None => {
                    look(&new, say)?;
                    Ok("Nothing was sent.".to_string())
                }
            }
        }
        Command::Back { thing, by } => kept::library()?.back(&thing, &by).await,
        Command::Delete {
            thing,
            version,
            for_good,
            by,
        } => {
            let by = by.as_deref().filter(|_| for_good);
            let say = |line: &str| println!("{line}");
            kept::library()?.delete((&thing, &version), by, say).await
        }
        Command::Offer { program, by, .. } => offer(program, by).await,
        Command::List => list().await,
        Command::Log => log().await,
        Command::Key { copy: None, .. } => kept::public_half(),
        Command::Key {
            copy: Some(copy),
            take: false,
        } => kept::make_key(&copy),
        Command::Key {
            copy: Some(copy),
            take: true,
        } => kept::take_key(&copy),
        Command::Spare {
            copy,
            go_over: false,
            ..
        } => kept::make_spare(&copy),
        Command::Spare { copy, for_good, .. } => kept::use_spare(&copy, for_good).await,
        Command::Bucket => kept::take_bucket().await,
    }
}

async fn offer(program: Option<PathBuf>, by: Option<String>) -> Result<String> {
    let by = by.unwrap_or_default();
    let Some(program) = program else {
        return kept::library()?.no_offer(&by).await;
    };
    let signed = Signed::read(&program, UPDATE_KEY)?;
    println!("{}", signed.said());
    if by.is_empty() {
        return Ok("Nothing was sent.".to_string());
    }
    kept::library()?.offer(signed, &by).await
}

async fn list() -> Result<String> {
    let list = kept::library()?.list().await?;
    let lines = lines(&list);
    Ok(match lines.is_empty() {
        true => "The library is empty.".to_string(),
        false => lines.join("\n"),
    })
}

async fn log() -> Result<String> {
    let log = kept::library()?.log().await?;
    let line = |entry: &library::Entry| {
        let did = match entry.did {
            Did::PutUp => "put up",
            Did::TookBack => "took back",
            Did::Deleted => "deleted",
        };
        let when = entry.when.strftime("%Y-%m-%d %H:%M UTC");
        let (by, thing, version) = (&entry.by, &entry.thing, &entry.version);
        format!("{when}  {by} {did} {thing} {version}")
    };
    Ok(match log.is_empty() {
        true => "Nothing went up yet.".to_string(),
        false => log.iter().map(line).collect::<Vec<_>>().join("\n"),
    })
}

fn ask(question: &str) -> Result<String> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut typed = String::new();
    std::io::stdin().read_line(&mut typed)?;
    Ok(typed)
}
