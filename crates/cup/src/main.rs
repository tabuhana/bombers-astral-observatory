use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Result;
use clap::{Parser, Subcommand};
use cup::{Cup, Home, SystemKeys, stay};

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
    /// What `cup on` leaves running
    #[command(hide = true)]
    Stay,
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
    if let Command::Stay = command {
        return stay(&home).await;
    }
    let cup = Cup {
        keys: Arc::new(SystemKeys::new(&home.astral)),
        home,
        program: std::env::current_exe()?,
        // The address is printed too, so a browser that won't open is no dead end.
        show: Box::new(|page| drop(open::that_detached(page))),
    };
    let said = match command {
        Command::On => cup.on().await?,
        _ => cup.off().await?,
    };
    println!("{said}");
    Ok(())
}
