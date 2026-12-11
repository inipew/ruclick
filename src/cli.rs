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
    /// Start autoclicking at the current pointer position.
    Start(StartArgs),
}

#[derive(Debug, Args)]
pub struct StartArgs {
    /// Mouse button to click.
    #[arg(long, value_enum, default_value_t = ButtonArg::Left)]
    pub button: ButtonArg,

    /// Target interval between the start of consecutive clicks (e.g., 100ms, 1s, 10000us).
    #[arg(long, default_value = "100ms")]
    pub interval: String,

    /// Number of clicks to perform; omit for unlimited clicks until Ctrl+C.
    #[arg(long)]
    pub count: Option<u64>,

    /// Initial delay before the first click, after virtual device settling (e.g., 0ms, 2s).
    #[arg(long, default_value = "0ms")]
    pub delay: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ButtonArg {
    Left,
    Right,
    Middle,
}
