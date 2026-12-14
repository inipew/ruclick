use std::fmt;
use std::num::NonZeroU64;
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

use crate::config::{ClickConfig, MIN_INTERVAL, MouseButton};

/// Operational state of the standby runtime controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeState {
    Standby,
    Running,
    ShuttingDown,
}

impl RuntimeState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standby => "standby",
            Self::Running => "running",
            Self::ShuttingDown => "shutting_down",
        }
    }
}

/// Commands accepted over the local Unix control socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommand {
    Start,
    Stop,
    SpeedUp,
    SpeedDown,
    Status,
}

impl ControlCommand {
    /// Parses a single trimmed protocol line into a `ControlCommand`.
    pub fn from_wire(line: &str) -> Option<Self> {
        match line.trim() {
            "START" => Some(Self::Start),
            "STOP" => Some(Self::Stop),
            "SPEED_UP" => Some(Self::SpeedUp),
            "SPEED_DOWN" => Some(Self::SpeedDown),
            "STATUS" => Some(Self::Status),
            _ => None,
        }
    }

    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Start => "START",
            Self::Stop => "STOP",
            Self::SpeedUp => "SPEED_UP",
            Self::SpeedDown => "SPEED_DOWN",
            Self::Status => "STATUS",
        }
    }
}

/// Snapshot of the runtime controller state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeStatus {
    pub state: RuntimeState,
    pub button: MouseButton,
    pub interval: Duration,
    pub count: Option<NonZeroU64>,
    pub clicks: u64,
}

impl RuntimeStatus {
    /// Formats a machine-readable single-line response for the control socket.
    pub fn to_wire_line(self) -> String {
        let count = match self.count {
            Some(n) => n.get().to_string(),
            None => "unlimited".to_string(),
        };
        format!(
            "OK state={} button={} interval_ms={} interval_us={} interval_ns={} count={} clicks={}",
            self.state.as_str(),
            button_str(self.button),
            self.interval.as_millis(),
            self.interval.as_micros(),
            self.interval.as_nanos(),
            count,
            self.clicks
        )
    }

    /// Formats a human-readable status block for `ruclick control status`.
    pub fn to_human_display(self) -> String {
        let cps = if self.interval.is_zero() {
            0.0
        } else {
            1_000_000_000.0 / self.interval.as_nanos() as f64
        };
        let count = match self.count {
            Some(n) => n.get().to_string(),
            None => "unlimited".to_string(),
        };
        format!(
            "state: {}\nbutton: {}\ninterval: {}\nspeed: {:.2} clicks/s (theoretical)\ncount: {}\nclicks: {}",
            self.state.as_str(),
            button_str(self.button),
            format_duration(self.interval),
            cps,
            count,
            self.clicks
        )
    }
}

/// Response returned by the runtime controller for a `ControlCommand`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlResponse {
    Ok(RuntimeStatus),
    Err { reason: String },
}

impl ControlResponse {
    pub fn to_wire_line(&self) -> String {
        match self {
            Self::Ok(status) => status.to_wire_line(),
            Self::Err { reason } => format!("ERR reason={reason}"),
        }
    }
}

impl fmt::Display for ControlResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_wire_line())
    }
}

/// Internal message delivered to the single runtime/scheduler loop.
#[derive(Debug)]
pub enum RuntimeCommand {
    Control {
        command: ControlCommand,
        reply: SyncSender<ControlResponse>,
    },
    Shutdown,
}

/// Decreases interval by 20% (`current * 4 / 5`) using integer nanosecond arithmetic.
///
/// Clamps to `MIN_INTERVAL` if `current > MIN_INTERVAL` and the scaled result falls below
/// `MIN_INTERVAL`. Returns an error if `current` is already at or below `MIN_INTERVAL`.
pub fn speed_up_interval(current: Duration) -> Result<Duration, &'static str> {
    if current <= MIN_INTERVAL {
        return Err("min_interval_reached");
    }

    let nanos = current.as_nanos();
    let scaled = nanos
        .checked_mul(4)
        .map(|v| v / 5)
        .ok_or("interval_overflow")?;
    let clamped = scaled.max(MIN_INTERVAL.as_nanos());
    let secs = u64::try_from(clamped / 1_000_000_000).map_err(|_| "interval_overflow")?;
    let subsec_nanos = (clamped % 1_000_000_000) as u32;
    Ok(Duration::new(secs, subsec_nanos))
}

/// Increases interval by 25% (`current * 5 / 4`, inverse of `* 0.8`) using checked arithmetic.
pub fn speed_down_interval(current: Duration) -> Result<Duration, &'static str> {
    let nanos = current.as_nanos();
    let scaled = nanos
        .checked_mul(5)
        .map(|v| v / 4)
        .ok_or("max_interval_reached")?;
    let secs = u64::try_from(scaled / 1_000_000_000).map_err(|_| "max_interval_reached")?;
    let subsec_nanos = (scaled % 1_000_000_000) as u32;
    let candidate = Duration::new(secs, subsec_nanos);

    if Instant::now().checked_add(candidate).is_none() {
        return Err("max_interval_reached");
    }
    Ok(candidate)
}

/// Owns the runtime state machine and dynamic interval for standby/hotkey mode.
#[derive(Debug, Clone)]
pub struct RuntimeController {
    state: RuntimeState,
    button: MouseButton,
    interval: Duration,
    count: Option<NonZeroU64>,
    clicks: u64,
}

impl RuntimeController {
    /// Creates a new `RuntimeController` initialized in `Standby`.
    pub fn new(config: &ClickConfig) -> Self {
        Self {
            state: RuntimeState::Standby,
            button: config.button,
            interval: config.interval,
            count: config.count,
            clicks: 0,
        }
    }

    pub fn state(&self) -> RuntimeState {
        self.state
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    pub fn record_click(&mut self) {
        self.clicks = self.clicks.saturating_add(1);
    }

    pub fn status(&self) -> RuntimeStatus {
        RuntimeStatus {
            state: self.state,
            button: self.button,
            interval: self.interval,
            count: self.count,
            clicks: self.clicks,
        }
    }

    /// Transitions `Running` back to `Standby` (used when finite count completes).
    pub fn finish_run_to_standby(&mut self) {
        if self.state == RuntimeState::Running {
            self.state = RuntimeState::Standby;
        }
    }

    /// Transitions any active state to `ShuttingDown`.
    pub fn request_shutdown(&mut self) {
        self.state = RuntimeState::ShuttingDown;
    }

    /// Applies a `ControlCommand` and returns the protocol response.
    pub fn apply_command(&mut self, command: ControlCommand) -> ControlResponse {
        if self.state == RuntimeState::ShuttingDown {
            return ControlResponse::Err {
                reason: "shutting_down".to_string(),
            };
        }

        match command {
            ControlCommand::Start => {
                if self.state == RuntimeState::Standby {
                    self.clicks = 0;
                    self.state = RuntimeState::Running;
                }
                ControlResponse::Ok(self.status())
            }
            ControlCommand::Stop => {
                if self.state == RuntimeState::Running {
                    self.state = RuntimeState::Standby;
                }
                ControlResponse::Ok(self.status())
            }
            ControlCommand::SpeedUp => match speed_up_interval(self.interval) {
                Ok(next) => {
                    self.interval = next;
                    ControlResponse::Ok(self.status())
                }
                Err(reason) => ControlResponse::Err {
                    reason: reason.to_string(),
                },
            },
            ControlCommand::SpeedDown => match speed_down_interval(self.interval) {
                Ok(next) => {
                    self.interval = next;
                    ControlResponse::Ok(self.status())
                }
                Err(reason) => ControlResponse::Err {
                    reason: reason.to_string(),
                },
            },
            ControlCommand::Status => ControlResponse::Ok(self.status()),
        }
    }
}

fn button_str(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "left",
        MouseButton::Right => "right",
        MouseButton::Middle => "middle",
    }
}

fn format_duration(d: Duration) -> String {
    let nanos = d.as_nanos();

    if nanos >= 1_000_000_000 {
        format_scaled_duration(nanos, 1_000_000_000, "s")
    } else if nanos >= 1_000_000 {
        format_scaled_duration(nanos, 1_000_000, "ms")
    } else if nanos >= 1_000 {
        format_scaled_duration(nanos, 1_000, "µs")
    } else {
        format!("{nanos} ns")
    }
}

/// Formats a duration to at most three decimal places, trimming trailing zeros.
/// Rounding is performed using integer arithmetic to avoid floating-point drift.
fn format_scaled_duration(nanos: u128, unit_nanos: u128, unit: &str) -> String {
    let thousandths = (nanos * 1_000 + unit_nanos / 2) / unit_nanos;
    let whole = thousandths / 1_000;
    let fraction = thousandths % 1_000;

    if fraction == 0 {
        format!("{whole} {unit}")
    } else {
        let fractional = format!("{fraction:03}");
        format!("{whole}.{} {unit}", fractional.trim_end_matches('0'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_config(interval_ms: u64) -> ClickConfig {
        ClickConfig {
            button: MouseButton::Left,
            interval: Duration::from_millis(interval_ms),
            count: None,
            delay: Duration::ZERO,
        }
    }

    #[test]
    fn format_duration_uses_human_readable_units() {
        assert_eq!(format_duration(Duration::from_nanos(284_217_600)), "284.218 ms");
        assert_eq!(format_duration(Duration::from_millis(100)), "100 ms");
        assert_eq!(format_duration(Duration::from_millis(1_250)), "1.25 s");
        assert_eq!(format_duration(Duration::from_micros(250)), "250 µs");
        assert_eq!(format_duration(Duration::from_nanos(10)), "10 ns");
    }

    #[test]
    fn format_duration_preserves_sub_microsecond_precision() {
        assert_eq!(format_duration(Duration::from_nanos(284_217_600)), "284217.6us");
        assert_eq!(format_duration(Duration::from_nanos(8_000_800)), "8000.8us");
        assert_eq!(format_duration(Duration::from_nanos(10)), "0.01us");
        assert_eq!(format_duration(Duration::from_nanos(1)), "0.001us");
    }

    #[test]
    fn format_duration_keeps_compact_exact_units() {
        assert_eq!(format_duration(Duration::from_millis(8)), "8ms");
        assert_eq!(format_duration(Duration::from_secs(2)), "2s");
    }

    #[test]
    fn state_machine_transitions_and_noops() {
        let mut rt = RuntimeController::new(&sample_config(100));
        assert_eq!(rt.state(), RuntimeState::Standby);

        // Stop while Standby is a no-op
        assert!(matches!(
            rt.apply_command(ControlCommand::Stop),
            ControlResponse::Ok(s) if s.state == RuntimeState::Standby
        ));

        // Start from Standby -> Running
        assert!(matches!(
            rt.apply_command(ControlCommand::Start),
            ControlResponse::Ok(s) if s.state == RuntimeState::Running
        ));

        // Repeated Start while Running is a no-op
        assert!(matches!(
            rt.apply_command(ControlCommand::Start),
            ControlResponse::Ok(s) if s.state == RuntimeState::Running
        ));

        // Stop from Running -> Standby
        assert!(matches!(
            rt.apply_command(ControlCommand::Stop),
            ControlResponse::Ok(s) if s.state == RuntimeState::Standby
        ));

        // Shutdown from either state
        rt.request_shutdown();
        assert_eq!(rt.state(), RuntimeState::ShuttingDown);
        assert!(matches!(
            rt.apply_command(ControlCommand::Start),
            ControlResponse::Err { reason } if reason == "shutting_down"
        ));
    }

    #[test]
    fn speed_arithmetic_matches_spec_examples() {
        let i1 = speed_up_interval(Duration::from_millis(100)).unwrap();
        assert_eq!(i1, Duration::from_millis(80));

        let i2 = speed_up_interval(i1).unwrap();
        assert_eq!(i2, Duration::from_millis(64));

        let i3 = speed_down_interval(i2).unwrap();
        assert_eq!(i3, Duration::from_millis(80));

        let i4 = speed_down_interval(i3).unwrap();
        assert_eq!(i4, Duration::from_millis(100));
    }

    #[test]
    fn speed_up_respects_minimum_interval() {
        // 12ms * 0.8 = 9.6ms -> clamped to 10ms
        assert_eq!(
            speed_up_interval(Duration::from_millis(12)).unwrap(),
            MIN_INTERVAL
        );
        // Already at 10ms -> rejected, interval unchanged
        assert_eq!(speed_up_interval(MIN_INTERVAL), Err("min_interval_reached"));
    }

    #[test]
    fn speed_down_rejects_overflow_without_changing_interval() {
        let mut rt = RuntimeController::new(&sample_config(100));
        rt.interval = Duration::from_secs(u64::MAX / 2);
        let original = rt.interval();
        let resp = rt.apply_command(ControlCommand::SpeedDown);
        assert!(matches!(
            resp,
            ControlResponse::Err { reason } if reason == "max_interval_reached"
        ));
        assert_eq!(rt.interval(), original);
    }

    #[test]
    fn speed_changes_work_in_both_standby_and_running() {
        let mut rt = RuntimeController::new(&sample_config(100));
        assert!(matches!(
            rt.apply_command(ControlCommand::SpeedUp),
            ControlResponse::Ok(s) if s.state == RuntimeState::Standby && s.interval == Duration::from_millis(80)
        ));

        rt.apply_command(ControlCommand::Start);
        assert!(matches!(
            rt.apply_command(ControlCommand::SpeedUp),
            ControlResponse::Ok(s) if s.state == RuntimeState::Running && s.interval == Duration::from_millis(64)
        ));
    }

    #[test]
    fn control_command_wire_roundtrip() {
        for cmd in [
            ControlCommand::Start,
            ControlCommand::Stop,
            ControlCommand::SpeedUp,
            ControlCommand::SpeedDown,
            ControlCommand::Status,
        ] {
            assert_eq!(ControlCommand::from_wire(cmd.as_wire()), Some(cmd));
        }
        assert_eq!(ControlCommand::from_wire("UNKNOWN"), None);
    }
}
