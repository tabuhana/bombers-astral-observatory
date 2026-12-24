use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Result, bail};
use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Parser, Subcommand};
use cup::{Act, Cup, Home, SystemKeys, here, my_page, page, stay};
use shared::{BANNER, PICTURE, Status, THINGS, Thing};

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
    /// Your profile and who sees what, or say something about yourself
    ///
    /// cup profile location Tokyo
    ///
    /// Whoever runs Astral can see what you put here.
    /// Places come from GeoNames (geonames.org), CC BY 4.0.
    #[command(verbatim_doc_comment)]
    Profile {
        #[arg(value_parser = thing())]
        what: Option<&'static Thing>,
        /// What to say. For location, a town, or `here` for where this computer is.
        /// For a picture or banner, a file: PNG, JPEG, GIF or WebP
        #[arg(requires = "what")]
        say: Vec<String>,
        /// Take it off your profile
        #[arg(long, requires = "what", conflicts_with = "say")]
        clear: bool,
    },
    /// Look at a friend's profile
    View {
        #[arg(required = true)]
        name: Vec<String>,
        /// Open their picture
        #[arg(long)]
        picture: bool,
        /// Open their banner
        #[arg(long, conflicts_with = "picture")]
        banner: bool,
    },
    /// Pick who sees something on your profile: all, nobody, or your groups
    Share {
        #[arg(value_parser = thing())]
        what: &'static Thing,
        #[arg(required = true)]
        with: Vec<String>,
    },
    /// Your groups, or put friends in one. Only you ever see them
    Group {
        group: Option<String>,
        friends: Vec<String>,
    },
    /// Take friends out of a group, or the whole group away
    Ungroup { group: String, friends: Vec<String> },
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
        here: Arc::new(here),
    };
    let said = match command {
        Command::On => cup.on().await?,
        Command::Off => cup.off().await?,
        Command::Friends => page(&cup.friends().await?),
        Command::Status { status } => cup.status(status).await?,
        Command::Profile { what: None, .. } => my_page(&cup.mine().await?),
        Command::Profile {
            what: Some(what),
            clear: true,
            ..
        } => cup.clear(what).await?,
        Command::Profile {
            what: Some(what),
            say,
            ..
        } => match say[..] {
            [] => cup.look(what).await?,
            _ => cup.fill(what, &say.join(" ")).await?,
        },
        Command::View {
            name,
            picture,
            banner,
        } => {
            let name = name.join(" ");
            let what = [(picture, PICTURE), (banner, BANNER)];
            let what = what.iter().find(|(asked, _)| *asked);
            match what.and_then(|(_, word)| Thing::called(word)) {
                Some(thing) => cup.see(&name, thing).await?,
                None => cup.view(&name).await?,
            }
        }
        Command::Share { what, with } => cup.share(what, &with).await?,
        Command::Group { group: None, .. } => cup.groups().await?,
        Command::Group {
            group: Some(group),
            friends,
        } => cup.join(&group, &friends).await?,
        Command::Ungroup { group, friends } => cup.leave(&group, &friends).await?,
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

fn thing() -> impl TypedValueParser<Value = &'static Thing> {
    let words = PossibleValuesParser::new(THINGS.iter().map(|thing| thing.word));
    words.try_map(|word| Thing::called(&word).ok_or("not on a profile"))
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
