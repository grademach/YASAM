//! YASAM: Yet Another Steam Achievement Manager.

mod changes;
mod cli;
mod games;
mod kv;
mod model;
mod packageinfo;
mod schema;
mod service;
mod steam;
#[cfg(test)]
mod testutil;
mod ui;
mod worker;

use std::process::ExitCode;

use clap::Parser;

use cli::{Cli, Command};

fn main() -> ExitCode {
    let command = Cli::parse().command.unwrap_or(Command::Gui);
    // SAFETY: nothing has started a thread yet.
    unsafe { steam::set_app_id(command.appid()) };
    match command {
        Command::Gui => ui::run(),
        Command::Worker { appid } => match worker::run(appid) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("yasam worker: {e}");
                ExitCode::FAILURE
            }
        },
        command => cli::run(&command).into(),
    }
}
