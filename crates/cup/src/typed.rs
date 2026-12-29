//! `cup` as it is typed, whichever program that reaches.

use std::ffi::OsString;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Result, bail};
use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Parser, Subcommand};
use shared::{BANNER, LibraryKeys, PICTURE, Status, THINGS, Thing};
use tokio::io::{BufReader, stdin};

use crate::get::library_keys;
use crate::{Act, Cup, Get, Home, Stays, SystemKeys, get, here, my_page, page, stay};

#[derive(Parser)]
#[command(version, about = "Connects this computer to your friends on Bombers")]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Connect, and stay connected until `cup off`
    On {
        /// For Bombers: says and asks everything in lines of JSON
        #[arg(long, hide = true)]
        lines: bool,
        /// Only when already signed in, so no browser ever opens
        #[arg(long, hide = true, requires = "lines")]
        signed_in: bool,
        /// Goes off by itself when the program with this number ends
        #[arg(long, hide = true, requires = "lines")]
        with: Option<u32>,
    },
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
    /// Connect straight to a friend, to pass files of any size
    ///
    /// Both type it, each with the other's name: cup p2p Kafei
    ///
    /// Files go from one computer to the other and never through Astral. Your friend's
    /// computer sees your internet address, and you see theirs.
    ///
    /// cup p2p stop    closes it
    #[command(verbatim_doc_comment)]
    P2p { name: Vec<String> },
    /// Send files to the friend you're connected with by cup p2p
    Send {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Who, when you're connected with more than one
        #[arg(long)]
        to: Option<String>,
    },
    /// How much you keep on Astral, and how much you can
    Space,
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
    /// For admins: everyone here, how much they keep, and who is an admin
    #[command(hide = true)]
    Admin {
        #[command(subcommand)]
        what: Option<Admin>,
    },
    /// Fetches something from the library, for Bombers
    ///
    /// Works while cup is off. Says how it goes in lines of JSON.
    #[command(hide = true)]
    Get {
        thing: String,
        #[arg(long)]
        into: PathBuf,
        /// Which Bombers it's for
        #[arg(long, default_value_t = u32::MAX, hide_default_value = true)]
        bombers: u32,
        /// Only say what the newest is
        #[arg(long)]
        check: bool,
    },
    /// The public halves of the library's keys built into this cup, for packing Bombers
    #[command(hide = true)]
    Keys,
    /// What `cup on` leaves running
    #[command(hide = true)]
    Stay {
        #[arg(long)]
        with: Option<u32>,
    },
}

#[derive(Subcommand)]
enum Admin {
    /// Make someone an admin. Only the owner can
    Add(Name),
    /// Take that back
    Remove(Name),
    /// How much everyone can keep, like 2GB or 500MB
    ///
    /// With a name it's only for them, and `usual` gives them what everyone gets again.
    Space { much: String, name: Vec<String> },
}

#[derive(clap::Args)]
struct Name {
    #[arg(required = true)]
    name: Vec<String>,
}

/// What somebody typed after `cup`. It asks and answers in the terminal this runs in, and
/// may end the program.
pub async fn typed(
    words: impl IntoIterator<Item = OsString>,
    home: impl FnOnce() -> Result<Home>,
    stays: Stays,
) -> ExitCode {
    let words = std::iter::once("cup".into()).chain(words);
    let command = Args::parse_from(words).command;
    let went = match command {
        Command::Get {
            thing,
            into,
            bombers,
            check,
        } => {
            let asked = Get {
                thing,
                into,
                bombers,
                check,
            };
            fetch(home, &asked).await
        }
        Command::Keys => {
            print(serde_json::to_string(&LibraryKeys::built_in()).expect("only words"));
            Ok(true)
        }
        command => run(command, home, stays).await.map(|()| true),
    };
    match went {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn fetch(home: impl FnOnce() -> Result<Home>, asked: &Get) -> Result<bool> {
    let home = home()?;
    let tell = |told| print(serde_json::to_string(&told).expect("only words and numbers"));
    Ok(get(&home, &library_keys(), asked, &tell).await)
}

fn print(line: String) {
    // Nobody reads it any more, so nobody waits for the rest either.
    if writeln!(std::io::stdout(), "{line}").is_err() {
        std::process::exit(1);
    }
}

async fn run(command: Command, home: impl FnOnce() -> Result<Home>, stays: Stays) -> Result<()> {
    let home = home()?;
    let cup = Cup {
        keys: Arc::new(SystemKeys::new(&home.astral)),
        home,
        stays,
        // The address is printed too, so a browser that won't open is no dead end.
        show: Box::new(|page| drop(open::that_detached(page))),
        ask: Arc::new(ask),
        here: Arc::new(here),
    };
    let said = match command {
        Command::On { lines: false, .. } => cup.on().await?,
        Command::On {
            lines: true,
            signed_in,
            with,
        } => {
            let on = cup
                .on_in_lines(BufReader::new(stdin()), &print, !signed_in, with)
                .await;
            // Whoever is reading what's typed would hold up a usual end.
            std::process::exit(i32::from(!on));
        }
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
        Command::P2p { name } => match name.first().map(String::as_str) {
            None => cup.p2p().await?,
            Some("stop") => cup.p2p_stop(&name[1..].join(" ")).await?,
            Some(_) => {
                let tell = |said: &str| print(said.to_string());
                cup.p2p_with(&name.join(" "), &tell).await?
            }
        },
        Command::Send { files, to } => {
            let went = cup.send(&files, to.as_deref(), &goes).await;
            goes("");
            went?
        }
        Command::Space => cup.space().await?,
        Command::Admin { what: None } => cup.everyone().await?,
        Command::Admin { what: Some(what) } => match what {
            Admin::Add(who) => cup.make_admin(&who.name.join(" "), true).await?,
            Admin::Remove(who) => cup.make_admin(&who.name.join(" "), false).await?,
            Admin::Space { much, name } => cup.limit(&much, &name.join(" ")).await?,
        },
        Command::Code => cup.friends().await?.code,
        Command::Add { code } => cup.add(&code.join(" ")).await?,
        Command::Accept(who) => cup.act(Act::Accept, &who.name.join(" ")).await?,
        Command::Decline(who) => cup.act(Act::Decline, &who.name.join(" ")).await?,
        Command::Remove(who) => cup.act(Act::Remove, &who.name.join(" ")).await?,
        Command::Block(who) => cup.act(Act::Block, &who.name.join(" ")).await?,
        Command::Unblock(who) => cup.act(Act::Unblock, &who.name.join(" ")).await?,
        Command::Stay { with } => return stay(&cup.home, with).await,
        Command::Get { .. } | Command::Keys => unreachable!("done before"),
    };
    println!("{said}");
    Ok(())
}

/// Over the line before, for somebody who is watching.
fn goes(said: &str) {
    let mut out = std::io::stdout();
    if out.is_terminal() {
        let _ = write!(out, "\r\x1b[K{said}").and_then(|()| out.flush());
    }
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
