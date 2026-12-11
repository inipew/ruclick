use std::cell::{Cell, RefCell};
use std::num::NonZeroU64;
use std::time::{Duration, Instant};

use ruclick::config::{ClickConfig, MouseButton};
use ruclick::controller::{WaitOutcome, run_session};
use ruclick::error::RuclickError;
use ruclick::input::InputBackend;
use ruclick::scheduler::Clock;

struct FakeClock {
    origin: Instant,
    elapsed: Cell<Duration>,
    waits: RefCell<Vec<Duration>>,
    cancel_on_wait: Option<usize>,
    wait_calls: Cell<usize>,
}

impl FakeClock {
    fn new(cancel_on_wait: Option<usize>) -> Self {
        Self {
            origin: Instant::now(),
            elapsed: Cell::new(Duration::ZERO),
            waits: RefCell::new(Vec::new()),
            cancel_on_wait,
            wait_calls: Cell::new(0),
        }
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.origin + self.elapsed.get()
    }

    fn wait_timeout(&self, duration: Duration) -> Result<WaitOutcome, RuclickError> {
        let idx = self.wait_calls.get() + 1;
        self.wait_calls.set(idx);
        self.waits.borrow_mut().push(duration);
        self.elapsed.set(self.elapsed.get() + duration);
        if self.cancel_on_wait == Some(idx) {
            Ok(WaitOutcome::Cancelled)
        } else {
            Ok(WaitOutcome::Completed)
        }
    }
}

struct RecordingBackend {
    presses: usize,
    releases: usize,
    shutdowns: usize,
    fail_release: bool,
    fail_shutdown: bool,
}

impl RecordingBackend {
    fn new() -> Self {
        Self {
            presses: 0,
            releases: 0,
            shutdowns: 0,
            fail_release: false,
            fail_shutdown: false,
        }
    }
}

impl InputBackend for RecordingBackend {
    fn press(&mut self, _button: MouseButton) -> Result<(), RuclickError> {
        self.presses += 1;
        Ok(())
    }

    fn release(&mut self, _button: MouseButton) -> Result<(), RuclickError> {
        self.releases += 1;
        if self.fail_release {
            return Err(RuclickError::ReleaseFailed("release failed".into()));
        }
        Ok(())
    }

    fn shutdown(&mut self) -> Result<(), RuclickError> {
        self.shutdowns += 1;
        if self.fail_shutdown {
            return Err(RuclickError::ReleaseFailed(
                "recovery release failed".into(),
            ));
        }
        Ok(())
    }
}

fn sample_config(delay_ms: u64, count: u64) -> ClickConfig {
    ClickConfig {
        button: MouseButton::Left,
        interval: Duration::from_millis(100),
        count: Some(NonZeroU64::new(count).unwrap()),
        delay: Duration::from_millis(delay_ms),
    }
}

#[test]
fn cancellation_during_settling_prevents_delay_and_clicks() {
    let mut backend = RecordingBackend::new();
    let clock = FakeClock::new(Some(1));
    let cfg = sample_config(500, 3);

    let summary = run_session(&cfg, Duration::from_millis(200), &mut backend, &clock).unwrap();
    assert_eq!(summary.clicks_completed, 0);
    assert!(summary.cancelled);
    assert_eq!(backend.presses, 0);
    assert_eq!(backend.shutdowns, 1);
    assert_eq!(&*clock.waits.borrow(), &[Duration::from_millis(200)]);
}

#[test]
fn cancellation_during_user_delay_prevents_clicks() {
    let mut backend = RecordingBackend::new();
    let clock = FakeClock::new(Some(2));
    let cfg = sample_config(500, 3);

    let summary = run_session(&cfg, Duration::from_millis(200), &mut backend, &clock).unwrap();
    assert_eq!(summary.clicks_completed, 0);
    assert!(summary.cancelled);
    assert_eq!(backend.presses, 0);
    assert_eq!(backend.shutdowns, 1);
    assert_eq!(
        &*clock.waits.borrow(),
        &[Duration::from_millis(200), Duration::from_millis(500)]
    );
}

#[test]
fn release_failure_with_successful_recovery_preserves_release_error() {
    let mut backend = RecordingBackend::new();
    backend.fail_release = true;
    let clock = FakeClock::new(None);
    let cfg = sample_config(0, 2);

    let err = run_session(&cfg, Duration::from_millis(200), &mut backend, &clock).unwrap_err();
    assert!(matches!(err, RuclickError::ReleaseFailed(_)));
    assert_eq!(backend.presses, 1);
    assert_eq!(backend.shutdowns, 1);
}

#[test]
fn release_failure_with_failed_recovery_reports_recovery_failed() {
    let mut backend = RecordingBackend::new();
    backend.fail_release = true;
    backend.fail_shutdown = true;
    let clock = FakeClock::new(None);
    let cfg = sample_config(0, 2);

    let err = run_session(&cfg, Duration::from_millis(200), &mut backend, &clock).unwrap_err();
    assert!(matches!(err, RuclickError::RecoveryFailed { .. }));
    assert_eq!(backend.shutdowns, 1);
}
