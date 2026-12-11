mod cli;
mod config;
mod controller;
mod error;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command};
use crate::config::ClickConfig;
use crate::controller::{CancelSignal, install_ctrlc_handler};
use crate::error::RuclickError;

fn run() -> Result<(), RuclickError> {
    let cli = Cli::parse();
    let config = match &cli.command {
        Command::Start(args) => ClickConfig::from_start_args(args)?,
    };

    let cancel = CancelSignal::new();
    install_ctrlc_handler(cancel)?;

    // Phase 2/3 will wire the uinput backend and scheduler here.
    let _ = config;
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            err.exit_code()
        }
    }
}
