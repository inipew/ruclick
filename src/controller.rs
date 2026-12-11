use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::config::ClickConfig;
use crate::error::RuclickError;
use crate::input::InputBackend;
use crate::scheduler::{self, Clock, RunSummary};

/// Outcome of a cancellable wait operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitOutcome {
    Completed,
    Cancelled,
}

/// Thread-safe cancellation signal backed by a `Condvar` to avoid busy polling.
#[derive(Debug, Clone)]
pub struct CancelSignal {
    inner: Arc<(Mutex<bool>, Condvar)>,
}

impl Default for CancelSignal {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelSignal {
    /// Creates an active, uncancelled `CancelSignal`.
    pub fn new() -> Self {
        Self {
            inner: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }

    /// Marks the signal as cancelled and wakes any waiting thread.
    ///
    /// Safe to call from `ctrlc` handler context (performs no I/O).
    pub fn cancel(&self) {
        let (lock, cvar) = &*self.inner;
        let mut cancelled = match lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *cancelled = true;
        cvar.notify_all();
    }

    /// Returns `true` if cancellation has already been requested.
    pub fn is_cancelled(&self) -> bool {
        let (lock, _) = &*self.inner;
        let cancelled = match lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *cancelled
    }

    /// Waits for `duration` or until `cancel()` is called.
    pub fn wait_timeout(&self, duration: Duration) -> Result<WaitOutcome, RuclickError> {
        if duration.is_zero() {
            return Ok(if self.is_cancelled() {
                WaitOutcome::Cancelled
            } else {
                WaitOutcome::Completed
            });
        }

        let deadline = Instant::now().checked_add(duration).ok_or_else(|| {
            RuclickError::InvalidDuration(
                "wait duration overflows monotonic clock Instant".to_string(),
            )
        })?;

        let (lock, cvar) = &*self.inner;
        let mut cancelled = match lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };

        while !*cancelled {
            let now = Instant::now();
            if now >= deadline {
                return Ok(WaitOutcome::Completed);
            }
            let remaining = deadline.saturating_duration_since(now);
            let (guard, timeout_res) = match cvar.wait_timeout(cancelled, remaining) {
                Ok(res) => res,
                Err(poisoned) => poisoned.into_inner(),
            };
            cancelled = guard;
            if *cancelled {
                return Ok(WaitOutcome::Cancelled);
            }
            if timeout_res.timed_out() && Instant::now() >= deadline {
                return Ok(WaitOutcome::Completed);
            }
        }

        Ok(WaitOutcome::Cancelled)
    }
}

/// Installs the `Ctrl+C` handler wired to `CancelSignal`.
pub fn install_ctrlc_handler(signal: CancelSignal) -> Result<(), RuclickError> {
    ctrlc::set_handler(move || {
        signal.cancel();
    })
    .map_err(|e| RuclickError::SignalHandlerFailed(e.to_string()))
}

/// Runs the full autoclick session lifecycle: settling wait, user delay, scheduler, and shutdown.
pub fn run_session<B: InputBackend, C: Clock>(
    config: &ClickConfig,
    settle_delay: Duration,
    backend: &mut B,
    clock: &C,
) -> Result<RunSummary, RuclickError> {
    let run_result = (|| {
        if clock.wait_timeout(settle_delay)? == WaitOutcome::Cancelled {
            return Ok(RunSummary {
                clicks_completed: 0,
                cancelled: true,
            });
        }

        if clock.wait_timeout(config.delay)? == WaitOutcome::Cancelled {
            return Ok(RunSummary {
                clicks_completed: 0,
                cancelled: true,
            });
        }

        scheduler::run_schedule(config, backend, clock)
    })();

    let shutdown_result = backend.shutdown();
    match (run_result, shutdown_result) {
        (Ok(summary), Ok(())) => Ok(summary),
        (Err(orig), Ok(())) => Err(orig),
        (Ok(_), Err(rec)) => Err(rec),
        (Err(orig), Err(rec)) => Err(RuclickError::RecoveryFailed {
            original: orig.to_string(),
            recovery: rec.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn wait_timeout_completes_when_not_cancelled() {
        let signal = CancelSignal::new();
        assert_eq!(
            signal.wait_timeout(Duration::from_millis(5)).unwrap(),
            WaitOutcome::Completed
        );
        assert!(!signal.is_cancelled());
    }

    #[test]
    fn wait_timeout_wakes_promptly_on_cancel() {
        let signal = CancelSignal::new();
        let trigger = signal.clone();

        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            trigger.cancel();
        });

        let start = Instant::now();
        let outcome = signal.wait_timeout(Duration::from_secs(5)).unwrap();
        let elapsed = start.elapsed();

        handle.join().unwrap();
        assert_eq!(outcome, WaitOutcome::Cancelled);
        assert!(signal.is_cancelled());
        assert!(
            elapsed < Duration::from_secs(1),
            "wait did not wake promptly: {elapsed:?}"
        );
    }

    #[test]
    fn zero_duration_respects_existing_cancellation() {
        let signal = CancelSignal::new();
        assert_eq!(
            signal.wait_timeout(Duration::ZERO).unwrap(),
            WaitOutcome::Completed
        );
        signal.cancel();
        assert_eq!(
            signal.wait_timeout(Duration::ZERO).unwrap(),
            WaitOutcome::Cancelled
        );
    }

    #[test]
    fn wait_timeout_rejects_instant_overflow_without_panicking() {
        let signal = CancelSignal::new();
        let err = signal.wait_timeout(Duration::MAX).unwrap_err();
        assert!(matches!(err, RuclickError::InvalidDuration(_)));
    }
}
