use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Result, bail};
use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Parser, Subcommand};
use cup::{Act, Cup, Home, SystemKeys, page, stay};
use shared::Status;

#[derive(Parser)]
#[command(version, about = "Connects this computer to your friends on Bombers")]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Connect, and stay connected until `cup off`
    On,
    /// Disconnect. You stay signed in
    Off,
    /// Your friends, who is online, and who is asking
    Friends,
    /// What your friends see. Alone, it says what that is now
    Status {
        #[arg(value_parser = PossibleValuesParser::new(Status::ALL.map(Status::word))
            .try_map(|word| word.parse::<Status>()))]
        status: Option<Status>,
    },
    /// Your friend code, to give to someone
    Code,
    /// Ask someone to be your friend, with their code
    Add {
        #[arg(required = true)]
        code: Vec<String>,
    },
    /// Say yes to someone who asked
    Accept(Name),
    /// Say no to someone who asked
    Decline(Name),
    /// Stop being friends, or take back asking
    Remove(Name),
    /// Remove someone, and never hear from them again
    Block(Name),
    /// Let someone ask you again
    Unblock(Name),
    /// What `cup on` leaves running
    #[command(hide = true)]
    Stay,
}

#[derive(clap::Args)]
struct Name {
    #[arg(required = true)]
    name: Vec<String>,
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Args::parse().command).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<()> {
    let home = Home::find()?;
    let cup = Cup {
        keys: Arc::new(SystemKeys::new(&home.astral)),
        home,
        program: std::env::current_exe()?,
        // The address is printed too, so a browser that won't open is no dead end.
        show: Box::new(|page| drop(open::that_detached(page))),
        ask: Arc::new(ask),
    };
    let said = match command {
        Command::On => cup.on().await?,
        Command::Off => cup.off().await?,
        Command::Friends => page(&cup.friends().await?),
        Command::Status { status } => cup.status(status).await?,
        Command::Code => cup.friends().await?.code,
        Command::Add { code } => cup.add(&code.join(" ")).await?,
        Command::Accept(who) => cup.act(Act::Accept, &who.name.join(" ")).await?,
        Command::Decline(who) => cup.act(Act::Decline, &who.name.join(" ")).await?,
        Command::Remove(who) => cup.act(Act::Remove, &who.name.join(" ")).await?,
        Command::Block(who) => cup.act(Act::Block, &who.name.join(" ")).await?,
        Command::Unblock(who) => cup.act(Act::Unblock, &who.name.join(" ")).await?,
        Command::Stay => return stay(&cup.home).await,
    };
    println!("{said}");
    Ok(())
}

fn ask(question: &str) -> Result<String> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut typed = String::new();
    if std::io::stdin().read_line(&mut typed)? == 0 {
        bail!("\nNobody answered, so nothing changed.");
    }
    Ok(typed)
}
