use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;

use ruclick::cli::{Cli, Command};
use ruclick::config::ClickConfig;
use ruclick::controller::{CancelSignal, install_ctrlc_handler, run_session};
use ruclick::error::RuclickError;
use ruclick::scheduler::SystemClock;
use ruclick::uinput::UinputMouse;

/// Provisional cancellable settling delay after virtual device creation.
const DEVICE_SETTLE_DELAY: Duration = Duration::from_millis(200);

fn run() -> Result<(), RuclickError> {
    let cli = Cli::parse();
    let config = match &cli.command {
        Command::Start(args) => ClickConfig::from_start_args(args)?,
    };

    let cancel = CancelSignal::new();
    install_ctrlc_handler(cancel.clone())?;

    let mut device = UinputMouse::create()?;
    let clock = SystemClock::new(&cancel);
    run_session(&config, DEVICE_SETTLE_DELAY, &mut device, &clock)?;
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
