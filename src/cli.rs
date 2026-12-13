use clap::{Args, Parser, Subcommand, ValueEnum};

/// Command-line interface for `ruclick`.
#[derive(Debug, Parser)]
#[command(
    name = "ruclick",
    version,
    about = "Lightweight native Linux CLI autoclicker using uinput"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Start autoclicking (or enter standby mode for hotkey control).
    Start(StartArgs),

    /// Send a control command to a running `ruclick start --standby` instance.
    Control(ControlArgs),
}

#[derive(Debug, Args)]
pub struct StartArgs {
    /// Mouse button to click.
    #[arg(long, value_enum, default_value_t = ButtonArg::Left)]
    pub button: ButtonArg,

    /// Target interval between the start of consecutive clicks (e.g., 100ms, 1s, 10000us).
    #[arg(long, default_value = "100ms")]
    pub interval: String,

    /// Number of clicks to perform; omit for unlimited clicks until stopped.
    #[arg(long)]
    pub count: Option<u64>,

    /// Initial delay before the first click, after virtual device settling (e.g., 0ms, 2s).
    #[arg(long, default_value = "0ms")]
    pub delay: String,

    /// Start in standby mode and listen for `ruclick control` commands over a Unix socket.
    #[arg(long)]
    pub standby: bool,

    /// Disable the Quickshell status overlay in `--standby` mode.
    #[arg(long)]
    pub no_overlay: bool,

    /// Overlay background opacity in `--standby` mode (0.1 to 1.0).
    #[arg(long, default_value_t = 0.85)]
    pub opacity: f64,
}

#[derive(Debug, Args)]
pub struct ControlArgs {
    #[command(subcommand)]
    pub action: ControlAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Subcommand)]
pub enum ControlAction {
    /// Start autoclicking if currently in standby.
    Start,
    /// Stop autoclicking and return to standby without exiting.
    Stop,
    /// Increase click speed by 20% (decrease interval by 20%).
    SpeedUp,
    /// Decrease click speed by 20% (increase interval by 25%).
    SpeedDown,
    /// Display current runtime state and interval.
    Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ButtonArg {
    Left,
    Right,
    Middle,
}
