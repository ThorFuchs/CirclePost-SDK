//! `circlepost-cli`: a developer and test tool for CirclePost (SDK-D24).

mod chat;
mod console;
mod forming;
mod profile;

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use circlepost::mls::{FormationStage, FormationStatus};
use circlepost::Phase;
use circlepost_chat::{visible, Way};
use clap::{Args, Parser, Subcommand};

use console::{print, Console};
use forming::Forming;
use profile::{Keys, Profile, Settings};

/// Why a command failed, in words for the person.
#[derive(Debug)]
pub struct Failure(String);

impl Failure {
    pub fn new(text: impl Into<String>) -> Self {
        Failure(text.into())
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<circlepost::Error> for Failure {
    fn from(e: circlepost::Error) -> Self {
        Failure(match e {
            circlepost::Error::Closed { .. } => "the Circle is closed".into(),
            circlepost::Error::Leaving => "you are leaving or have left this Circle; 'leave' tells which".into(),
            e => visible(&e.to_string()),
        })
    }
}

impl From<circlepost_chat::Error> for Failure {
    fn from(e: circlepost_chat::Error) -> Self {
        match e {
            circlepost_chat::Error::Sdk(e) => e.into(),
            circlepost_chat::Error::Carrier(e) => Failure(format!("the others cannot be reached: {e}")),
            e => Failure(e.to_string()),
        }
    }
}

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Failure(e.to_string())
    }
}

/// Developer and test tool for CirclePost.
///
/// Messages and codes go to standard output, everything else to standard
/// error. Exit code 0 means done, 1 failed, 2 wrong usage.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Directory of all profiles [default: the data directory of the user]
    #[arg(long, global = true, env = "CIRCLEPOST_HOME", hide_env_values = true)]
    home: Option<PathBuf>,
    #[arg(long, short, global = true, env = "CIRCLEPOST_PROFILE", default_value = "default", hide_env_values = true)]
    profile: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create and list profiles
    #[command(subcommand)]
    Profile(ProfileCommand),
    /// Form, join and list Circles
    #[command(subcommand)]
    Circle(CircleCommand),
    /// Send a message
    Send {
        #[command(flatten)]
        circle: Which,
        /// The message; without it, standard input is read to its end.
        /// Other programs and the shell history can see arguments
        text: Option<String>,
    },
    /// Show new messages and end
    Pull(Which),
    /// Show messages as they arrive
    Watch {
        #[command(flatten)]
        circle: Which,
        /// Longest time in seconds between two looks at the server
        #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u64).range(1..=3600))]
        longest_wait: u64,
    },
    /// Leave a Circle, which closes it for all members
    Leave {
        #[command(flatten)]
        circle: Which,
        /// Do not ask
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Args)]
struct Which {
    /// The first characters of the ID from 'circle list'; not needed with
    /// one Circle
    #[arg(long, short, allow_hyphen_values = true)]
    circle: Option<String>,
}

/// How the messages of the formation reach the others.
#[derive(Args)]
#[group(required = true, multiple = false)]
struct Via {
    /// Find the others in the local network, also phones
    #[arg(long)]
    lan: bool,
    /// Use a directory that all members can reach
    #[arg(long, value_name = "DIRECTORY")]
    via: Option<PathBuf>,
}

impl Via {
    fn way(&self) -> Way<'_> {
        self.via.as_deref().map_or(Way::Lan, Way::Directory)
    }
}

#[derive(Subcommand)]
enum ProfileCommand {
    /// Create the profile that --profile names
    Create {
        /// Your name for the other members
        #[arg(long)]
        label: String,
        /// The Delivery Service, such as https://delivery.example
        #[arg(long)]
        server: String,
        /// Where the keys are kept
        #[arg(long, value_enum, default_value = "system")]
        keys: Keys,
        /// Connect without TLS to this port of this computer, for a local
        /// test server
        #[arg(long, value_name = "PORT", conflicts_with = "ca_file")]
        loopback_port: Option<u16>,
        /// PEM file with certificates to trust besides those of the system
        #[arg(long, value_name = "FILE")]
        ca_file: Option<PathBuf>,
        /// File with an enrollment token, for a server that asks for one
        #[arg(long, value_name = "FILE")]
        enrollment_token_file: Option<PathBuf>,
    },
    /// List the profiles
    List,
}

#[derive(Subcommand)]
enum CircleCommand {
    /// Form a Circle with the people of these names
    New {
        #[command(flatten)]
        via: Via,
        /// Show an invitation text to copy instead of a code to type
        #[arg(long)]
        text: bool,
        #[arg(required = true)]
        others: Vec<String>,
    },
    /// Join a Circle with a code or an invitation text
    Join(Via),
    /// Go on with a formation that was interrupted
    Resume {
        #[command(flatten)]
        via: Via,
        #[command(flatten)]
        circle: Which,
    },
    /// End a formation that is not active yet
    Stop {
        #[command(flatten)]
        via: Via,
        #[command(flatten)]
        circle: Which,
    },
    /// List Circles and formations
    List,
}

fn absolute(path: Option<PathBuf>) -> Result<Option<PathBuf>, Failure> {
    Ok(path.map(std::path::absolute).transpose()?)
}

fn unfinished(status: &FormationStatus) -> bool {
    status.stage != FormationStage::Activated && status.stopped.is_none()
}

async fn run(cli: Cli) -> Result<(), Failure> {
    let home = cli.home.or_else(profile::default_home).ok_or_else(|| Failure::new("no home directory; use --home"))?;
    let name = cli.profile;
    match cli.command {
        Command::Profile(ProfileCommand::Create { label, server, keys, loopback_port, ca_file, enrollment_token_file }) => {
            circlepost::core::formation::records::check_label(&label).map_err(|e| Failure::new(format!("--label: {e}")))?;
            let (ca_file, enrollment_token_file) = (absolute(ca_file)?, absolute(enrollment_token_file)?);
            let settings = Settings { id: profile::new_id(), label, server, keys, loopback_port, ca_file, enrollment_token_file };
            profile::create(&home, &name, settings).await?;
            eprintln!("Created the profile '{name}'.");
            Ok(())
        }
        Command::Profile(ProfileCommand::List) => {
            for (name, settings) in profile::list(&home)? {
                print(&format!("{name}\t{}\t{}", visible(&settings.label), visible(&settings.server)))?;
            }
            Ok(())
        }
        Command::Circle(command) => circle(&Profile::open(&home, &name).await?, command).await,
        Command::Send { circle, text } => {
            let text = match text {
                Some(text) => text,
                None => {
                    let mut text = String::new();
                    std::io::stdin().read_to_string(&mut text)?;
                    text.trim_end_matches(['\r', '\n']).to_string()
                }
            };
            chat::send(&member(&home, &name, circle).await?.0, &text).await
        }
        Command::Pull(circle) => {
            let (member, names) = member(&home, &name, circle).await?;
            chat::pull(&member, &names).await
        }
        Command::Watch { circle, longest_wait } => {
            let (member, names) = member(&home, &name, circle).await?;
            chat::watch(&member, &names, Duration::from_secs(longest_wait)).await
        }
        Command::Leave { circle, yes } => {
            let (member, _) = member(&home, &name, circle).await?;
            if !yes && !Console::new().confirm("Leaving closes the Circle for all members. Leave?").await? {
                return Err(Failure::new("nothing was changed"));
            }
            chat::leave(&member).await
        }
    }
}

async fn member(
    home: &Path,
    name: &str,
    circle: Which,
) -> Result<(circlepost::CircleMember, std::collections::HashMap<String, String>), Failure> {
    Profile::open(home, name).await?.member(circle.circle.as_deref()).await
}

async fn circle(profile: &Profile, command: CircleCommand) -> Result<(), Failure> {
    let mut console = Console::new();
    let status = match command {
        CircleCommand::New { via, text, others } => {
            let mut forming = Forming::new(profile, &mut console, via.way(), text)?;
            let result = forming.create(others).await;
            forming.close().await;
            result?
        }
        CircleCommand::Join(via) => {
            let mut forming = Forming::new(profile, &mut console, via.way(), false)?;
            let result = forming.join().await;
            forming.close().await;
            result?
        }
        CircleCommand::Resume { via, circle } => {
            let status = profile.select(circle.circle.as_deref(), "interrupted formation", unfinished).await?;
            let mut forming = Forming::new(profile, &mut console, via.way(), false)?;
            let result = forming.resume(status).await;
            forming.close().await;
            result?
        }
        CircleCommand::Stop { via, circle } => {
            let status = profile.select(circle.circle.as_deref(), "unfinished formation", unfinished).await?;
            let mut forming = Forming::new(profile, &mut console, via.way(), false)?;
            let result = forming.stop(status).await;
            forming.close().await;
            result?;
            eprintln!("The formation has ended.");
            return Ok(());
        }
        CircleCommand::List => {
            for status in profile.formations().await? {
                let state = match (&status.stopped, status.stage, profile.phase(&status).await?) {
                    (Some(_), _, _) => "stopped",
                    (None, FormationStage::Activated, Some(Phase::Closed | Phase::Erased)) => "closed",
                    (None, FormationStage::Activated, _) => "active",
                    _ => "forming",
                };
                let names: Vec<_> = status.slots.iter().filter(|s| !s.own).map(|s| visible(&s.display_label)).collect();
                print(&format!("{}\t{state}\t{}", &status.formation_id[..8], names.join(", ")))?;
            }
            return Ok(());
        }
    };
    let names: Vec<_> = status.slots.iter().filter(|s| !s.own).map(|s| visible(&s.display_label)).collect();
    print(&format!("The Circle with {} is active: {}", names.join(", "), &status.formation_id[..8]))?;
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}
