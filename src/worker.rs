//! Per-game worker process. Steam binds one AppID per process, so each opened game gets one.
//!
//! Protocol: one JSON object per line, a [`Request`] in and a [`Response`] out.

use std::io::{self, BufRead, Write};
use std::path::Path;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::changes::Plan;
use crate::model::{GameData, Number};
use crate::service::{GameClient, apply, load_game};
use crate::steam::{SteamClient, SteamError, steam_root};

#[derive(Debug, Serialize, Deserialize)]
pub enum Command {
    Load,
    /// Writes the changes; answers with the reloaded game.
    Apply {
        achievements: Plan,
        stats: IndexMap<String, Number>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub command: Command,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub result: Result<GameData, String>,
}

fn handle(
    client: Result<&impl GameClient, &SteamError>,
    command: Command,
    appid: u32,
    steam_root: &Path,
) -> Result<GameData, SteamError> {
    let client = client.map_err(Clone::clone)?;
    if let Command::Apply { achievements, stats } = command {
        apply(client, &achievements, &stats)?;
    }
    load_game(client, appid, steam_root, true)
}

/// Answers requests until the input ends. A failed connection is reported to every request.
fn serve(
    client: Result<&impl GameClient, &SteamError>,
    input: impl BufRead,
    mut output: impl Write,
    appid: u32,
    steam_root: &Path,
) -> io::Result<()> {
    for line in input.lines() {
        let Request { id, command } = serde_json::from_str(&line?)?;
        let result = handle(client, command, appid, steam_root).map_err(|e| e.to_string());
        let mut reply = serde_json::to_string(&Response { id, result })?;
        reply.push('\n');
        output.write_all(reply.as_bytes())?;
        output.flush()?;
    }
    Ok(())
}

pub fn run(appid: u32) -> io::Result<()> {
    // Keep the protocol on a private copy of stdout; anything Steam prints goes to stderr.
    let output = std::fs::File::from(rustix::io::fcntl_dupfd_cloexec(io::stdout(), 3)?);
    rustix::stdio::dup2_stdout(io::stderr())?;
    let root = steam_root().unwrap_or_default();
    let client = SteamClient::connect(appid);
    serve(client.as_ref(), io::stdin().lock(), output, appid, &root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::FakeClient;

    fn exchange(client: Result<&FakeClient, &SteamError>, commands: Vec<Command>) -> Vec<Response> {
        let input: String = (1..)
            .zip(commands)
            .map(|(id, command)| serde_json::to_string(&Request { id, command }).unwrap() + "\n")
            .collect();
        let mut output = Vec::new();
        let dir = tempfile::tempdir().unwrap();
        serve(client, input.as_bytes(), &mut output, 620, dir.path()).unwrap();
        String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn unlock(id: &str) -> Command {
        Command::Apply { achievements: Plan::from([(id.to_owned(), true)]), stats: IndexMap::new() }
    }

    #[test]
    fn load_and_apply() {
        let client = FakeClient::new(&[("A", None, "Alpha")]);
        let out = exchange(Ok(&client), vec![Command::Load, unlock("A")]);
        assert_eq!(out.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 2]);
        assert!(!out[0].result.as_ref().unwrap().achievements[0].achieved);
        assert!(out[1].result.as_ref().unwrap().achievements[0].achieved);
        assert_eq!(client.stored(), 1);
    }

    #[test]
    fn reports_a_failed_connection() {
        let out = exchange(Err(&SteamError::new("Start Steam and log in")), vec![Command::Load, Command::Load]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].result, Err("Start Steam and log in".to_owned()));
    }

    #[test]
    fn survives_command_errors() {
        let client = FakeClient::new(&[("A", None, "")]);
        let out = exchange(Ok(&client), vec![unlock("missing"), Command::Load]);
        assert!(out[0].result.as_ref().unwrap_err().contains("missing"));
        assert!(out[1].result.is_ok());
    }

    #[test]
    fn stat_types_survive_the_wire() {
        let stats = IndexMap::from([("i".to_owned(), Number::Int(5)), ("f".to_owned(), Number::Float(5.0))]);
        let request = Request { id: 1, command: Command::Apply { achievements: Plan::new(), stats: stats.clone() } };
        let json = serde_json::to_string(&request).unwrap();
        let Command::Apply { stats: back, .. } = serde_json::from_str::<Request>(&json).unwrap().command else {
            panic!("{json}")
        };
        assert_eq!(back, stats);
    }
}
