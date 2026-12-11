use std::cell::{Cell, RefCell};
use std::num::NonZeroU64;
use std::time::{Duration, Instant};

use ruclick::config::{ClickConfig, HOLD_DURATION, MouseButton};
use ruclick::controller::WaitOutcome;
use ruclick::error::RuclickError;
use ruclick::input::InputBackend;
use ruclick::scheduler::{Clock, next_deadline, run_schedule};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    Press(MouseButton),
    Release(MouseButton),
    Shutdown,
}

struct MockBackend {
    events: Vec<Event>,
    fail_on_press: Option<usize>,
    fail_on_release: Option<usize>,
    press_count: usize,
    release_count: usize,
    work_overhead: Duration,
    clock_advance: Option<Box<dyn Fn(Duration)>>,
}

impl MockBackend {
    fn new() -> Self {
        Self {
            events: Vec::new(),
            fail_on_press: None,
            fail_on_release: None,
            press_count: 0,
            release_count: 0,
            work_overhead: Duration::ZERO,
            clock_advance: None,
        }
    }
}

impl InputBackend for MockBackend {
    fn press(&mut self, button: MouseButton) -> Result<(), RuclickError> {
        self.press_count += 1;
        if let Some(cb) = &self.clock_advance {
            cb(self.work_overhead);
        }
        if self.fail_on_press == Some(self.press_count) {
            return Err(RuclickError::PressFailed("injected press error".into()));
        }
        self.events.push(Event::Press(button));
        Ok(())
    }

    fn release(&mut self, button: MouseButton) -> Result<(), RuclickError> {
        self.release_count += 1;
        if self.fail_on_release == Some(self.release_count) {
            return Err(RuclickError::ReleaseFailed("injected release error".into()));
        }
        self.events.push(Event::Release(button));
        Ok(())
    }

    fn shutdown(&mut self) -> Result<(), RuclickError> {
        self.events.push(Event::Shutdown);
        Ok(())
    }
}

struct FakeClock {
    origin: Instant,
    elapsed: Cell<Duration>,
    waits: RefCell<Vec<Duration>>,
    cancel_on_wait: Option<usize>,
    wait_calls: Cell<usize>,
}

impl FakeClock {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            elapsed: Cell::new(Duration::ZERO),
            waits: RefCell::new(Vec::new()),
            cancel_on_wait: None,
            wait_calls: Cell::new(0),
        }
    }

    fn with_cancel_on_wait(mut self, wait_index: usize) -> Self {
        self.cancel_on_wait = Some(wait_index);
        self
    }

    fn advance(&self, d: Duration) {
        self.elapsed.set(self.elapsed.get() + d);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.origin + self.elapsed.get()
    }

    fn wait_timeout(&self, duration: Duration) -> Result<WaitOutcome, RuclickError> {
        let call_idx = self.wait_calls.get() + 1;
        self.wait_calls.set(call_idx);
        self.waits.borrow_mut().push(duration);
        self.advance(duration);

        if self.cancel_on_wait == Some(call_idx) {
            Ok(WaitOutcome::Cancelled)
        } else {
            Ok(WaitOutcome::Completed)
        }
    }
}

fn config(button: MouseButton, interval_ms: u64, count: Option<u64>) -> ClickConfig {
    ClickConfig {
        button,
        interval: Duration::from_millis(interval_ms),
        count: count.map(|n| NonZeroU64::new(n).unwrap()),
        delay: Duration::ZERO,
    }
}

#[test]
fn finite_count_completes_exact_clicks() {
    let mut backend = MockBackend::new();
    let clock = FakeClock::new();
    let cfg = config(MouseButton::Left, 100, Some(3));

    let summary = run_schedule(&cfg, &mut backend, &clock).unwrap();
    assert_eq!(summary.clicks_completed, 3);
    assert!(!summary.cancelled);
    assert_eq!(
        backend.events,
        vec![
            Event::Press(MouseButton::Left),
            Event::Release(MouseButton::Left),
            Event::Press(MouseButton::Left),
            Event::Release(MouseButton::Left),
            Event::Press(MouseButton::Left),
            Event::Release(MouseButton::Left),
        ]
    );
}

#[test]
fn unlimited_count_runs_until_cancelled() {
    let mut backend = MockBackend::new();
    // Click 1: wait(0), wait(5ms), wait(95ms) -> Click 2: wait(0), wait(5ms), wait(95ms) CANCELLED
    let clock = FakeClock::new().with_cancel_on_wait(6);
    let cfg = config(MouseButton::Right, 100, None);

    let summary = run_schedule(&cfg, &mut backend, &clock).unwrap();
    assert_eq!(summary.clicks_completed, 2);
    assert!(summary.cancelled);
}

#[test]
fn cancellation_during_hold_still_releases_button() {
    let mut backend = MockBackend::new();
    // Wait 1 = zero check before press; Wait 2 = HOLD_DURATION (5ms) -> cancelled
    let clock = FakeClock::new().with_cancel_on_wait(2);
    let cfg = config(MouseButton::Middle, 100, Some(5));

    let summary = run_schedule(&cfg, &mut backend, &clock).unwrap();
    assert_eq!(summary.clicks_completed, 1);
    assert!(summary.cancelled);
    assert_eq!(
        backend.events,
        vec![
            Event::Press(MouseButton::Middle),
            Event::Release(MouseButton::Middle),
        ]
    );
}

#[test]
fn press_failure_stops_scheduler() {
    let mut backend = MockBackend::new();
    backend.fail_on_press = Some(2);
    let clock = FakeClock::new();
    let cfg = config(MouseButton::Left, 100, Some(5));

    let err = run_schedule(&cfg, &mut backend, &clock).unwrap_err();
    assert!(matches!(err, RuclickError::PressFailed(_)));
    assert_eq!(
        backend.events,
        vec![
            Event::Press(MouseButton::Left),
            Event::Release(MouseButton::Left),
        ]
    );
}

#[test]
fn release_failure_stops_scheduler() {
    let mut backend = MockBackend::new();
    backend.fail_on_release = Some(1);
    let clock = FakeClock::new();
    let cfg = config(MouseButton::Left, 100, Some(5));

    let err = run_schedule(&cfg, &mut backend, &clock).unwrap_err();
    assert!(matches!(err, RuclickError::ReleaseFailed(_)));
    assert_eq!(backend.events, vec![Event::Press(MouseButton::Left)]);
}

#[test]
fn missed_deadlines_skip_slots_without_bursts() {
    let origin = Instant::now();
    let interval = Duration::from_millis(100);
    // Current deadline was 0ms, now is 350ms (missed 100ms, 200ms, 300ms).
    let next = next_deadline(origin, interval, origin + Duration::from_millis(350)).unwrap();
    assert_eq!(next, origin + Duration::from_millis(400));

    // Exact boundary: now == 100ms -> next must be strictly in the future (200ms).
    let next_exact = next_deadline(origin, interval, origin + Duration::from_millis(100)).unwrap();
    assert_eq!(next_exact, origin + Duration::from_millis(200));
}

#[test]
fn next_deadline_returns_error_on_overflow() {
    let now = Instant::now();
    let err = next_deadline(now, Duration::MAX, now).unwrap_err();
    assert!(matches!(err, RuclickError::InvalidDuration(_)));
}

#[test]
fn deadline_progression_does_not_accumulate_work_drift() {
    let clock = std::rc::Rc::new(FakeClock::new());
    let clock_ref = clock.clone();

    let mut backend = MockBackend::new();
    backend.work_overhead = Duration::from_millis(2);
    backend.clock_advance = Some(Box::new(move |d| clock_ref.advance(d)));

    let cfg = config(MouseButton::Left, 100, Some(3));
    let summary = run_schedule(&cfg, &mut backend, clock.as_ref()).unwrap();
    assert_eq!(summary.clicks_completed, 3);

    // Filter out zero-duration cancellation checks; each inter-click wait should be
    // 100ms - 5ms (hold) - 2ms (work) = 93ms, proving work duration does not shift cadence.
    let waits = clock.waits.borrow();
    let inter_click_waits: Vec<Duration> = waits
        .iter()
        .copied()
        .filter(|&d| d != Duration::ZERO && d != HOLD_DURATION)
        .collect();
    assert_eq!(
        inter_click_waits,
        vec![Duration::from_millis(93), Duration::from_millis(93)]
    );
}
