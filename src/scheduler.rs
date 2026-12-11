use std::time::{Duration, Instant};

use crate::config::{ClickConfig, HOLD_DURATION};
use crate::controller::{CancelSignal, WaitOutcome};
use crate::error::RuclickError;
use crate::input::InputBackend;

/// Minimal monotonic clock and cancellable wait abstraction for deterministic testing.
pub trait Clock {
    fn now(&self) -> Instant;
    fn wait_timeout(&self, duration: Duration) -> Result<WaitOutcome, RuclickError>;
}

/// Production clock backed by `std::time::Instant` and `CancelSignal`.
pub struct SystemClock<'a> {
    cancel: &'a CancelSignal,
}

impl<'a> SystemClock<'a> {
    pub fn new(cancel: &'a CancelSignal) -> Self {
        Self { cancel }
    }
}

impl Clock for SystemClock<'_> {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wait_timeout(&self, duration: Duration) -> Result<WaitOutcome, RuclickError> {
        self.cancel.wait_timeout(duration)
    }
}

/// Summary of a completed or cancelled scheduler run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunSummary {
    pub clicks_completed: u64,
    pub cancelled: bool,
}

/// Computes the next future deadline aligned to `interval`, skipping any missed slots
/// so delayed execution never produces catch-up bursts.
pub fn next_deadline(
    current_deadline: Instant,
    interval: Duration,
    now: Instant,
) -> Result<Instant, RuclickError> {
    let candidate = current_deadline.checked_add(interval).ok_or_else(|| {
        RuclickError::InvalidDuration("scheduler deadline overflows monotonic clock".to_string())
    })?;
    if candidate > now {
        return Ok(candidate);
    }

    let elapsed = now.saturating_duration_since(current_deadline);
    let interval_nanos = interval.as_nanos();
    if interval_nanos == 0 {
        return Ok(now);
    }

    let steps = (elapsed.as_nanos() / interval_nanos) + 1;
    if let Some(aligned) = u32::try_from(steps)
        .ok()
        .and_then(|s| interval.checked_mul(s))
        .and_then(|delta| current_deadline.checked_add(delta))
        .filter(|&d| d > now)
    {
        return Ok(aligned);
    }

    now.checked_add(interval).ok_or_else(|| {
        RuclickError::InvalidDuration("scheduler deadline overflows monotonic clock".to_string())
    })
}

/// Executes the autoclick schedule until `count` is reached, cancelled, or an error occurs.
pub fn run_schedule<B: InputBackend, C: Clock>(
    config: &ClickConfig,
    backend: &mut B,
    clock: &C,
) -> Result<RunSummary, RuclickError> {
    let mut clicks_completed: u64 = 0;
    let mut deadline = clock.now();
    let target_count = config.count.map(|n| n.get());

    loop {
        if let Some(limit) = target_count
            && clicks_completed >= limit
        {
            return Ok(RunSummary {
                clicks_completed,
                cancelled: false,
            });
        }

        let now = clock.now();
        if deadline > now
            && clock.wait_timeout(deadline.saturating_duration_since(now))?
                == WaitOutcome::Cancelled
        {
            return Ok(RunSummary {
                clicks_completed,
                cancelled: true,
            });
        }

        // Best-effort non-atomic check: if cancellation has already been observed before
        // initiating `press`, do not start a new click. If Ctrl+C arrives asynchronously
        // after this check or during `press`, `release` is still attempted below.
        if clock.wait_timeout(Duration::ZERO)? == WaitOutcome::Cancelled {
            return Ok(RunSummary {
                clicks_completed,
                cancelled: true,
            });
        }

        backend.press(config.button)?;

        let hold_outcome = clock.wait_timeout(HOLD_DURATION)?;
        backend.release(config.button)?;
        clicks_completed += 1;

        if hold_outcome == WaitOutcome::Cancelled {
            return Ok(RunSummary {
                clicks_completed,
                cancelled: true,
            });
        }

        if let Some(limit) = target_count
            && clicks_completed >= limit
        {
            return Ok(RunSummary {
                clicks_completed,
                cancelled: false,
            });
        }

        deadline = next_deadline(deadline, config.interval, clock.now())?;
    }
}
