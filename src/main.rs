use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;

use ruclick::cli::{Cli, Command};
use ruclick::config::ClickConfig;
use ruclick::controller::{CancelSignal, WaitOutcome, install_ctrlc_handler};
use ruclick::error::RuclickError;
use ruclick::input::InputBackend;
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
    let settle_outcome = cancel.wait_timeout(DEVICE_SETTLE_DELAY);

    let run_result = if settle_outcome == WaitOutcome::Completed {
        // Phase 3 will run the scheduler loop here using `config` and `cancel`.
        let _ = config;
        Ok(())
    } else {
        Ok(())
    };

    let shutdown_result = device.shutdown();
    match (run_result, shutdown_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(orig), Ok(())) => Err(orig),
        (Ok(()), Err(rec)) => Err(rec),
        (Err(orig), Err(rec)) => Err(RuclickError::RecoveryFailed {
            original: orig.to_string(),
            recovery: rec.to_string(),
        }),
    }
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
