//! Command-line interface. With no arguments it starts the GUI.

use std::error::Error;
use std::io::{self, BufRead, Write};
use std::path::Path;

use clap::{Args, Parser, Subcommand, value_parser};
use gtk::glib;

use crate::changes::{CHEAT_DISCLAIMER, Plan, plan_all, same_time, split_plan};
use crate::games::{Apps, list_owned_games};
use crate::model::GameData;
use crate::service::{GameClient, apply, load_game};
use crate::steam::{SteamClient, SteamError, steam_root};

/// Steam Achievement Manager for Linux
#[derive(Debug, Parser)]
#[command(name = "yasam", version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Open the graphical interface (default)
    Gui,
    /// List owned games
    List {
        /// Include games without known achievements
        #[arg(long)]
        all: bool,
    },
    /// Show a game's achievements
    Show {
        #[arg(value_parser = value_parser!(u32).range(1..))]
        appid: u32,
    },
    /// Unlock achievements
    Unlock(Change),
    /// Lock achievements
    Lock(Change),
    /// Lock achievements unlocked at the same time as a given one
    Uncheat {
        #[arg(value_parser = value_parser!(u32).range(1..))]
        appid: u32,
        /// API name of an achievement unlocked by a cheat
        anchor: String,
        /// Also match unlock times up to this far from it
        #[arg(long, value_name = "SECONDS", default_value_t = 0)]
        tolerance: u32,
        /// Do not ask for confirmation
        #[arg(long, short)]
        yes: bool,
    },
    /// Serve one game to the GUI over stdin and stdout
    #[command(hide = true)]
    Worker { appid: u32 },
}

#[derive(Debug, Args)]
pub struct Change {
    #[arg(value_parser = value_parser!(u32).range(1..))]
    appid: u32,
    /// Achievement API names
    #[arg(required_unless_present = "all")]
    ids: Vec<String>,
    /// Every achievement
    #[arg(long)]
    all: bool,
    /// Do not ask for confirmation
    #[arg(long, short)]
    yes: bool,
}

impl Command {
    /// The app this process has to be for Steam, or 0 for none.
    pub fn appid(&self) -> u32 {
        match self {
            Command::Gui | Command::List { .. } => 0,
            Command::Unlock(change) | Command::Lock(change) => change.appid,
            Command::Show { appid } | Command::Uncheat { appid, .. } | Command::Worker { appid } => *appid,
        }
    }
}

type Outcome = Result<u8, Box<dyn Error>>;

/// Runs a command against Steam and returns the exit code.
pub fn run(command: &Command) -> u8 {
    let mut out = io::stdout().lock();
    let connect = || -> Result<_, SteamError> { Ok((steam_root()?, SteamClient::connect(command.appid())?)) };
    let outcome = match connect() {
        Ok((root, client)) => execute(command, &client, &root, &mut io::stdin().lock(), &mut out),
        Err(e) => Err(e.into()),
    };
    match outcome {
        Ok(code) => code,
        // Whoever was reading, such as `head`, has seen enough.
        Err(e) if e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) => 0,
        Err(e) => {
            eprintln!("yasam: {e}");
            2
        }
    }
}

fn execute(
    command: &Command,
    client: &impl GameClient,
    steam_root: &Path,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Outcome {
    let load = |with_global| load_game(client, command.appid(), steam_root, with_global);
    match command {
        Command::Gui | Command::Worker { .. } => unreachable!("handled by main"),
        Command::List { all } => list(client, steam_root, *all, out),
        Command::Show { .. } => show(&load(true)?, out),
        Command::Unlock(change) | Command::Lock(change) => {
            let game = load(false)?;
            let plan = plan_change(&game, change, matches!(command, Command::Unlock(_)))?;
            confirm_and_apply(client, &game, &plan, change.yes, input, out)
        }
        Command::Uncheat { anchor, tolerance, yes, .. } => {
            writeln!(out, "{}\n", wrap(CHEAT_DISCLAIMER, 88))?;
            let game = load(false)?;
            let matches = same_time(&game.achievements, anchor, *tolerance)?;
            let plan = matches.into_iter().map(|a| (a.id.clone(), false)).collect();
            confirm_and_apply(client, &game, &plan, *yes, input, out)
        }
    }
}

fn list(apps: &impl Apps, steam_root: &Path, all: bool, out: &mut dyn Write) -> Outcome {
    for g in list_owned_games(apps, steam_root) {
        if all || g.has_achievements {
            writeln!(out, "{:>8} {} {}", g.appid, if g.has_achievements { ' ' } else { '-' }, g.name)?;
        }
    }
    Ok(0)
}

fn show(game: &GameData, out: &mut dyn Write) -> Outcome {
    let total = game.achievements.len();
    writeln!(out, "{} ({}): {} / {total} unlocked", game.name, game.appid, game.unlocked_count())?;
    for a in &game.achievements {
        let mark = if a.achieved { 'x' } else { ' ' };
        let percent = a.global_percent.map_or(" ".repeat(6), |p| format!("{p:5.1}%"));
        let flags = if a.protected { " (protected)" } else { "" };
        writeln!(out, "[{mark}] {percent} {}{flags}  [{}]  {}", a.name, a.id, when(a.unlock_time))?;
        if !a.description.is_empty() {
            writeln!(out, "            {}", a.description)?;
        }
    }
    Ok(0)
}

fn plan_change(game: &GameData, change: &Change, target: bool) -> Result<Plan, String> {
    if change.all {
        return Ok(plan_all(&game.achievements, target));
    }
    let mut plan = Plan::new();
    let mut unknown = Vec::new();
    for id in &change.ids {
        match game.achievement(id) {
            None => unknown.push(id.as_str()),
            Some(a) if a.protected => eprintln!("Skipping protected achievement {id}"),
            Some(a) if a.achieved != target => {
                plan.insert(id.clone(), target);
            }
            Some(_) => {}
        }
    }
    if unknown.is_empty() { Ok(plan) } else { Err(format!("Unknown achievement(s): {}", unknown.join(", "))) }
}

fn confirm_and_apply(
    client: &impl GameClient,
    game: &GameData,
    plan: &Plan,
    yes: bool,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Outcome {
    if plan.is_empty() {
        writeln!(out, "Nothing to change.")?;
        return Ok(0);
    }
    let (unlock, lock) = split_plan(plan, game);
    for (title, items) in [("Unlock", unlock), ("Lock", lock)] {
        if items.is_empty() {
            continue;
        }
        writeln!(out, "{title} ({}):", items.len())?;
        for a in items {
            writeln!(out, "  {}  [{}]", a.name, a.id)?;
        }
    }
    if !yes {
        write!(out, "Apply {} change(s) to your Steam account? [y/N] ", plan.len())?;
        out.flush()?;
        let mut answer = String::new();
        input.read_line(&mut answer)?;
        if !matches!(&*answer.trim().to_lowercase(), "y" | "yes") {
            writeln!(out, "Aborted, nothing was changed.")?;
            return Ok(1);
        }
    }
    apply(client, plan, &Default::default())?;
    writeln!(out, "Stored {} change(s).", plan.len())?;
    Ok(0)
}

fn when(time: u32) -> String {
    if time == 0 {
        return String::new();
    }
    glib::DateTime::from_unix_local(time.into())
        .and_then(|t| t.format("%Y-%m-%d %H:%M:%S"))
        .map(Into::into)
        .unwrap_or_default()
}

fn wrap(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut column = 0;
    for word in text.split_whitespace() {
        let len = word.chars().count();
        if column > 0 && column + 1 + len > width {
            out.push('\n');
            column = 0;
        } else if column > 0 {
            out.push(' ');
            column += 1;
        }
        out.push_str(word);
        column += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::FakeClient;

    fn client() -> FakeClient {
        FakeClient::new(&[
            ("A", None, "Alpha"),
            ("B", Some(1000), "Beta"),
            ("C", Some(1000), "Gamma"),
            ("D", Some(5000), "Delta"),
        ])
    }

    /// Runs a command line, answering any prompt with `answer`.
    fn yasam(client: &FakeClient, args: &str, answer: &str) -> (Result<u8, String>, String) {
        let cli = Cli::try_parse_from(["yasam"].into_iter().chain(args.split_whitespace())).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut out = Vec::new();
        let code = execute(&cli.command.unwrap(), client, dir.path(), &mut answer.as_bytes(), &mut out);
        (code.map_err(|e| e.to_string()), String::from_utf8(out).unwrap())
    }

    #[test]
    fn arguments_are_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
        assert!(Cli::try_parse_from(["yasam"]).unwrap().command.is_none());
        assert!(Cli::try_parse_from(["yasam", "unlock", "620"]).is_err());
        assert!(Cli::try_parse_from(["yasam", "show", "0"]).is_err());
    }

    #[test]
    fn show_lists_achievements() {
        let (code, out) = yasam(&client(), "show 620", "");
        assert_eq!(code, Ok(0));
        assert!(out.contains("Alpha") && out.contains("Beta") && out.contains("3 / 4 unlocked"), "{out}");
    }

    #[test]
    fn asks_and_aborts_unless_told_yes() {
        for answer in ["n\n", "\n", "", "yeah\n"] {
            let client = client();
            let (code, out) = yasam(&client, "unlock 620 A", answer);
            assert_eq!(code, Ok(1));
            assert!(out.contains("Unlock (1)"));
            assert!(client.calls.borrow().is_empty());
        }
    }

    #[test]
    fn yes_skips_the_prompt() {
        let client = client();
        let (code, out) = yasam(&client, "unlock 620 A --yes", "");
        assert_eq!(code, Ok(0));
        assert!(!out.contains("[y/N]"));
        assert!(client.achieved("A"));
        assert_eq!(client.stored(), 1);
    }

    #[test]
    fn unknown_ids_change_nothing() {
        let client = client();
        let (code, _) = yasam(&client, "unlock 620 A NOPE --yes", "");
        assert_eq!(code, Err("Unknown achievement(s): NOPE".to_owned()));
        assert!(client.calls.borrow().is_empty());
    }

    #[test]
    fn lock_all() {
        let client = client();
        assert_eq!(yasam(&client, "lock 620 --all", "Y\n").0, Ok(0));
        assert!(["A", "B", "C", "D"].iter().all(|id| !client.achieved(id)));
    }

    #[test]
    fn nothing_to_do() {
        let client = client();
        let (code, out) = yasam(&client, "unlock 620 B --yes", "");
        assert_eq!((code, &*out), (Ok(0), "Nothing to change.\n"));
        assert_eq!(client.stored(), 0);
    }

    #[test]
    fn uncheat_locks_same_time() {
        let client = client();
        let (code, out) = yasam(&client, "uncheat 620 B --yes", "");
        assert_eq!(code, Ok(0));
        assert!(out.contains("advanced heuristics"));
        assert!(!client.achieved("B") && !client.achieved("C") && client.achieved("D"));
    }

    #[test]
    fn wraps_at_width() {
        assert_eq!(wrap("aa bb  cc d", 5), "aa bb\ncc d");
        assert!(wrap(CHEAT_DISCLAIMER, 88).lines().all(|l| l.len() <= 88));
    }
}
