use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use clap::Parser;

use ruclick::cli::{Cli, Command, ControlAction, StartArgs};
use ruclick::config::ClickConfig;
use ruclick::controller::{CancelSignal, install_ctrlc_handler, run_session};
use ruclick::error::RuclickError;
use ruclick::input::InputBackend;
use ruclick::ipc::{self, ControlServer};
use ruclick::runtime::{ControlCommand, ControlResponse, RuntimeCommand};
use ruclick::scheduler::{MpscClock, SystemClock, run_standby_session};
use ruclick::uinput::UinputMouse;

/// Provisional cancellable settling delay after virtual device creation.
const DEVICE_SETTLE_DELAY: Duration = Duration::from_millis(200);

fn run() -> Result<(), RuclickError> {
    let cli = Cli::parse();
    match &cli.command {
        Command::Start(args) if args.standby => run_standby(args),
        Command::Start(args) => run_immediate(args),
        Command::Control(args) => run_control(args.action),
    }
}

fn run_immediate(args: &StartArgs) -> Result<(), RuclickError> {
    let config = ClickConfig::from_start_args(args)?;

    let cancel = CancelSignal::new();
    install_ctrlc_handler(cancel.clone())?;

    let mut device = UinputMouse::create()?;
    let clock = SystemClock::new(&cancel);
    run_session(&config, DEVICE_SETTLE_DELAY, &mut device, &clock)?;
    Ok(())
}

fn run_standby(args: &StartArgs) -> Result<(), RuclickError> {
    let config = ClickConfig::from_start_args(args)?;
    let socket_path = ipc::resolve_socket_path()?;

    let (cmd_tx, cmd_rx) = mpsc::channel::<RuntimeCommand>();
    let sig_tx = cmd_tx.clone();
    ctrlc::set_handler(move || {
        let _ = sig_tx.send(RuntimeCommand::Shutdown);
    })
    .map_err(|e| RuclickError::SignalHandlerFailed(e.to_string()))?;

    let mut device = UinputMouse::create()?;

    match cmd_rx.recv_timeout(DEVICE_SETTLE_DELAY) {
        Ok(RuntimeCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
            return device.shutdown();
        }
        Ok(RuntimeCommand::Control { .. }) | Err(RecvTimeoutError::Timeout) => {}
    }

    let mut server = match ControlServer::bind_at(socket_path, cmd_tx) {
        Ok(srv) => srv,
        Err(err) => {
            return match device.shutdown() {
                Ok(()) => Err(err),
                Err(rec) => Err(RuclickError::RecoveryFailed {
                    original: err.to_string(),
                    recovery: rec.to_string(),
                }),
            };
        }
    };

    let clock = MpscClock::new(cmd_rx);
    let session_result = run_standby_session(&config, &mut device, &clock);
    server.shutdown();
    session_result
}

fn run_control(action: ControlAction) -> Result<(), RuclickError> {
    let command = match action {
        ControlAction::Start => ControlCommand::Start,
        ControlAction::Stop => ControlCommand::Stop,
        ControlAction::SpeedUp => ControlCommand::SpeedUp,
        ControlAction::SpeedDown => ControlCommand::SpeedDown,
        ControlAction::Status => ControlCommand::Status,
    };

    match ipc::send_control_command(command)? {
        ControlResponse::Ok(status) => {
            if command == ControlCommand::Status {
                println!("{}", status.to_human_display());
            } else {
                println!("{}", ControlResponse::Ok(status).to_wire_line());
            }
            Ok(())
        }
        ControlResponse::Err { reason } => Err(RuclickError::IpcClientFailed(reason)),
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
