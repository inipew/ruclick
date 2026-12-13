use std::num::NonZeroU64;
use std::time::Duration;

use crate::cli::{ButtonArg, StartArgs};
use crate::error::RuclickError;

/// Minimum allowed click interval in the MVP.
pub const MIN_INTERVAL: Duration = Duration::from_millis(10);

/// Fixed internal press-to-release hold duration in the MVP.
pub const HOLD_DURATION: Duration = Duration::from_millis(5);

/// Supported mouse buttons for autoclicking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

impl From<ButtonArg> for MouseButton {
    fn from(arg: ButtonArg) -> Self {
        match arg {
            ButtonArg::Left => Self::Left,
            ButtonArg::Right => Self::Right,
            ButtonArg::Middle => Self::Middle,
        }
    }
}

/// Validated runtime configuration for an autoclick session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClickConfig {
    pub button: MouseButton,
    pub interval: Duration,
    pub count: Option<NonZeroU64>,
    pub delay: Duration,
}

impl ClickConfig {
    /// Parses and validates CLI arguments into a `ClickConfig`.
    pub fn from_start_args(args: &StartArgs) -> Result<Self, RuclickError> {
        let interval = parse_duration(&args.interval)?;
        if interval < MIN_INTERVAL {
            return Err(RuclickError::InvalidConfig(format!(
                "interval '{}' is below the minimum allowed interval of {}ms",
                args.interval.trim(),
                MIN_INTERVAL.as_millis()
            )));
        }
        ensure_instant_representable("interval", interval)?;

        let count = match args.count {
            Some(0) => {
                return Err(RuclickError::InvalidConfig(
                    "--count 0 is invalid; omit --count for unlimited clicks".to_string(),
                ));
            }
            Some(n) => Some(NonZeroU64::new(n).expect("non-zero count")),
            None => None,
        };

        let delay = parse_duration(&args.delay)?;
        ensure_instant_representable("delay", delay)?;

        if !args.opacity.is_finite() || !(0.1..=1.0).contains(&args.opacity) {
            return Err(RuclickError::InvalidConfig(format!(
                "--opacity '{}' must be between 0.1 and 1.0",
                args.opacity
            )));
        }

        Ok(Self {
            button: args.button.into(),
            interval,
            count,
            delay,
        })
    }
}

fn ensure_instant_representable(name: &str, duration: Duration) -> Result<(), RuclickError> {
    if std::time::Instant::now().checked_add(duration).is_none() {
        return Err(RuclickError::InvalidDuration(format!(
            "{name} duration is too large to be represented by the system clock"
        )));
    }
    Ok(())
}

/// Parses a deterministic duration string using `us`, `ms`, or `s` units.
pub fn parse_duration(raw: &str) -> Result<Duration, RuclickError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(RuclickError::InvalidDuration(
            "duration cannot be empty; expected `<number><us|ms|s>` (e.g., 100ms, 2s)".to_string(),
        ));
    }

    if trimmed.starts_with('-') || trimmed.starts_with('+') {
        return Err(RuclickError::InvalidDuration(format!(
            "duration '{trimmed}' cannot have a sign prefix; expected a non-negative integer with unit `us`, `ms`, or `s`"
        )));
    }

    let split_idx = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(trimmed.len());

    let (num_part, unit_part) = trimmed.split_at(split_idx);
    if num_part.is_empty() {
        return Err(RuclickError::InvalidDuration(format!(
            "duration '{trimmed}' is missing a numeric value; expected `<number><us|ms|s>`"
        )));
    }

    let value: u64 = num_part.parse().map_err(|_| {
        RuclickError::InvalidDuration(format!(
            "duration '{trimmed}' overflows or is not a valid unsigned integer"
        ))
    })?;

    match unit_part {
        "us" => Ok(Duration::from_micros(value)),
        "ms" => Ok(Duration::from_millis(value)),
        "s" => Ok(Duration::from_secs(value)),
        "" => Err(RuclickError::InvalidDuration(format!(
            "duration '{trimmed}' is missing a unit; supported units are `us`, `ms`, and `s`"
        ))),
        other => Err(RuclickError::InvalidDuration(format!(
            "unsupported duration unit '{other}' in '{trimmed}'; supported units are `us`, `ms`, and `s`"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start_args(button: ButtonArg, interval: &str, count: Option<u64>, delay: &str) -> StartArgs {
        StartArgs {
            button,
            interval: interval.to_string(),
            count,
            delay: delay.to_string(),
            standby: false,
            no_overlay: false,
            opacity: 0.85,
        }
    }

    #[test]
    fn parse_valid_durations() {
        assert_eq!(parse_duration("100ms").unwrap(), Duration::from_millis(100));
        assert_eq!(parse_duration(" 2s ").unwrap(), Duration::from_secs(2));
        assert_eq!(parse_duration("500us").unwrap(), Duration::from_micros(500));
        assert_eq!(parse_duration("0ms").unwrap(), Duration::ZERO);
    }

    #[test]
    fn reject_invalid_durations() {
        for bad in [
            "",
            "   ",
            "-10ms",
            "+10ms",
            "100",
            "1.5s",
            "10m",
            "ms",
            "99999999999999999999999ms",
        ] {
            assert!(
                matches!(parse_duration(bad), Err(RuclickError::InvalidDuration(_))),
                "expected InvalidDuration for {bad:?}"
            );
        }
    }

    #[test]
    fn validate_valid_config() {
        let cfg =
            ClickConfig::from_start_args(&start_args(ButtonArg::Right, "10ms", Some(5), "0ms"))
                .unwrap();
        assert_eq!(cfg.button, MouseButton::Right);
        assert_eq!(cfg.interval, Duration::from_millis(10));
        assert_eq!(cfg.count, Some(NonZeroU64::new(5).unwrap()));
        assert_eq!(cfg.delay, Duration::ZERO);
    }

    #[test]
    fn validate_unlimited_count_when_omitted() {
        let cfg = ClickConfig::from_start_args(&start_args(ButtonArg::Middle, "100ms", None, "2s"))
            .unwrap();
        assert_eq!(cfg.count, None);
        assert_eq!(cfg.delay, Duration::from_secs(2));
    }

    #[test]
    fn reject_zero_count() {
        let err =
            ClickConfig::from_start_args(&start_args(ButtonArg::Left, "100ms", Some(0), "0ms"))
                .unwrap_err();
        assert!(matches!(err, RuclickError::InvalidConfig(_)));
    }

    #[test]
    fn reject_sub_minimum_interval() {
        for sub in ["0ms", "9ms", "9999us"] {
            let err = ClickConfig::from_start_args(&start_args(ButtonArg::Left, sub, None, "0ms"))
                .unwrap_err();
            assert!(
                matches!(err, RuclickError::InvalidConfig(_)),
                "expected InvalidConfig for {sub:?}"
            );
        }
    }

    #[test]
    fn reject_extreme_durations_that_overflow_instant() {
        let err_delay = ClickConfig::from_start_args(&start_args(
            ButtonArg::Left,
            "100ms",
            None,
            "18446744073709551615s",
        ))
        .unwrap_err();
        assert!(matches!(err_delay, RuclickError::InvalidDuration(_)));

        let err_interval = ClickConfig::from_start_args(&start_args(
            ButtonArg::Left,
            "18446744073709551615s",
            None,
            "0ms",
        ))
        .unwrap_err();
        assert!(matches!(err_interval, RuclickError::InvalidDuration(_)));
    }
}
