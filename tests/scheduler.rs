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

mod standby_tests {
    use std::collections::VecDeque;
    use std::sync::mpsc;

    use ruclick::runtime::{ControlCommand, ControlResponse, RuntimeCommand, RuntimeState};
    use ruclick::scheduler::{CommandClock, CommandPoll, run_standby_session};

    use super::*;

    enum ScriptItem {
        Cmd(ControlCommand),
        CmdAfter(Duration, ControlCommand),
        Shutdown,
        Timeout,
    }

    struct FakeCommandClock {
        origin: Instant,
        elapsed: Cell<Duration>,
        script: RefCell<VecDeque<ScriptItem>>,
        waits: RefCell<Vec<Duration>>,
    }

    impl FakeCommandClock {
        fn new(items: Vec<ScriptItem>) -> Self {
            Self {
                origin: Instant::now(),
                elapsed: Cell::new(Duration::ZERO),
                script: RefCell::new(items.into()),
                waits: RefCell::new(Vec::new()),
            }
        }
    }

    struct TrackingCommandClock {
        inner: FakeCommandClock,
        pending_rx: RefCell<Vec<mpsc::Receiver<ControlResponse>>>,
    }

    impl TrackingCommandClock {
        fn new(items: Vec<ScriptItem>) -> Self {
            Self {
                inner: FakeCommandClock::new(items),
                pending_rx: RefCell::new(Vec::new()),
            }
        }

        fn drain_replies(&self) -> Vec<ControlResponse> {
            self.pending_rx
                .borrow()
                .iter()
                .filter_map(|rx| rx.try_recv().ok())
                .collect()
        }
    }

    impl CommandClock for TrackingCommandClock {
        fn now(&self) -> Instant {
            self.inner.origin + self.inner.elapsed.get()
        }

        fn recv(&self) -> CommandPoll {
            match self.inner.script.borrow_mut().pop_front() {
                None | Some(ScriptItem::Shutdown) => CommandPoll::Command(RuntimeCommand::Shutdown),
                Some(ScriptItem::Timeout) => CommandPoll::Timeout,
                Some(ScriptItem::Cmd(command)) | Some(ScriptItem::CmdAfter(_, command)) => {
                    let (tx, rx) = mpsc::sync_channel(1);
                    self.pending_rx.borrow_mut().push(rx);
                    CommandPoll::Command(RuntimeCommand::Control { command, reply: tx })
                }
            }
        }

        fn recv_timeout(&self, timeout: Duration) -> CommandPoll {
            self.inner.waits.borrow_mut().push(timeout);
            match self.inner.script.borrow_mut().pop_front() {
                None | Some(ScriptItem::Shutdown) => CommandPoll::Command(RuntimeCommand::Shutdown),
                Some(ScriptItem::Timeout) => {
                    self.inner.elapsed.set(self.inner.elapsed.get() + timeout);
                    CommandPoll::Timeout
                }
                Some(ScriptItem::Cmd(command)) => {
                    let (tx, rx) = mpsc::sync_channel(1);
                    self.pending_rx.borrow_mut().push(rx);
                    CommandPoll::Command(RuntimeCommand::Control { command, reply: tx })
                }
                Some(ScriptItem::CmdAfter(elapsed, command)) => {
                    self.inner.elapsed.set(self.inner.elapsed.get() + elapsed);
                    let (tx, rx) = mpsc::sync_channel(1);
                    self.pending_rx.borrow_mut().push(rx);
                    CommandPoll::Command(RuntimeCommand::Control { command, reply: tx })
                }
            }
        }
    }

    #[test]
    fn standby_emits_no_clicks_before_start() {
        let mut backend = MockBackend::new();
        let clock = TrackingCommandClock::new(vec![
            ScriptItem::Cmd(ControlCommand::Status),
            ScriptItem::Cmd(ControlCommand::SpeedUp),
            ScriptItem::Shutdown,
        ]);
        let cfg = config(MouseButton::Left, 100, None);

        run_standby_session(&cfg, &mut backend, &clock).unwrap();
        assert_eq!(backend.events, vec![Event::Shutdown]);
        let replies = clock.drain_replies();
        assert_eq!(replies.len(), 2);
        assert!(matches!(
            replies[1],
            ControlResponse::Ok(s) if s.state == RuntimeState::Standby && s.interval == Duration::from_millis(80)
        ));
    }

    #[test]
    fn start_stop_start_cycles_without_terminating_process() {
        let mut backend = MockBackend::new();
        let clock = TrackingCommandClock::new(vec![
            ScriptItem::Cmd(ControlCommand::Start),
            // Click 1: hold timeout
            ScriptItem::Timeout,
            // Inter-click wait -> Stop arrives
            ScriptItem::Cmd(ControlCommand::Stop),
            // Back in Standby -> Start again
            ScriptItem::Cmd(ControlCommand::Start),
            // Click 2: hold timeout
            ScriptItem::Timeout,
            // Inter-click wait -> Shutdown
            ScriptItem::Shutdown,
        ]);
        let cfg = config(MouseButton::Left, 100, None);

        run_standby_session(&cfg, &mut backend, &clock).unwrap();
        assert_eq!(
            backend.events,
            vec![
                Event::Press(MouseButton::Left),
                Event::Release(MouseButton::Left),
                Event::Press(MouseButton::Left),
                Event::Release(MouseButton::Left),
                Event::Shutdown,
            ]
        );
    }

    #[test]
    fn stop_during_hold_still_releases_before_returning_to_standby() {
        let mut backend = MockBackend::new();
        let clock = TrackingCommandClock::new(vec![
            ScriptItem::Cmd(ControlCommand::Start),
            // Stop arrives during the 5ms hold!
            ScriptItem::Cmd(ControlCommand::Stop),
            ScriptItem::Shutdown,
        ]);
        let cfg = config(MouseButton::Right, 100, None);

        run_standby_session(&cfg, &mut backend, &clock).unwrap();
        assert_eq!(
            backend.events,
            vec![
                Event::Press(MouseButton::Right),
                Event::Release(MouseButton::Right),
                Event::Shutdown,
            ]
        );
    }

    #[test]
    fn speed_up_during_wait_updates_next_deadline_without_burst() {
        let mut backend = MockBackend::new();
        let clock = TrackingCommandClock::new(vec![
            ScriptItem::Cmd(ControlCommand::Start),
            // Click 1 hold
            ScriptItem::Timeout,
            // SpeedUp arrives 50ms after click start (100ms -> 80ms).
            ScriptItem::CmdAfter(Duration::from_millis(50), ControlCommand::SpeedUp),
            // Only 25ms remain until the 80ms deadline anchored to click start.
            ScriptItem::Timeout,
            // Click 2 hold
            ScriptItem::Timeout,
            // Shutdown during next wait
            ScriptItem::Shutdown,
        ]);
        let cfg = config(MouseButton::Left, 100, None);

        run_standby_session(&cfg, &mut backend, &clock).unwrap();
        assert_eq!(
            backend.events,
            vec![
                Event::Press(MouseButton::Left),
                Event::Release(MouseButton::Left),
                Event::Press(MouseButton::Left),
                Event::Release(MouseButton::Left),
                Event::Shutdown,
            ]
        );
        // The deadline remains anchored to click start; the remaining wait is 25ms.
        assert_eq!(
            &*clock.inner.waits.borrow(),
            &[
                HOLD_DURATION,
                Duration::from_millis(95),
                Duration::from_millis(80),
                HOLD_DURATION,
                Duration::from_millis(75),
            ]
        );
    }

    #[test]
    fn speed_change_during_hold_preserves_hold_and_applies_to_next_wait() {
        let mut backend = MockBackend::new();
        let clock = TrackingCommandClock::new(vec![
            ScriptItem::Cmd(ControlCommand::Start),
            // SpeedUp arrives during 5ms hold, then remaining hold completes
            ScriptItem::Cmd(ControlCommand::SpeedUp),
            ScriptItem::Timeout,
            // Only 75ms remain because the 5ms hold already counts toward the interval.
            ScriptItem::Shutdown,
        ]);
        let cfg = config(MouseButton::Left, 100, None);

        run_standby_session(&cfg, &mut backend, &clock).unwrap();
        assert_eq!(
            backend.events,
            vec![
                Event::Press(MouseButton::Left),
                Event::Release(MouseButton::Left),
                Event::Shutdown,
            ]
        );
        let waits = clock.inner.waits.borrow();
        assert_eq!(waits[0], HOLD_DURATION);
        assert_eq!(*waits.last().unwrap(), Duration::from_millis(75));
    }

    #[test]
    fn finite_count_returns_to_standby_and_can_restart() {
        let mut backend = MockBackend::new();
        let clock = TrackingCommandClock::new(vec![
            ScriptItem::Cmd(ControlCommand::Start),
            // Run 1: 2 clicks
            ScriptItem::Timeout, // hold 1
            ScriptItem::Timeout, // wait 1->2
            ScriptItem::Timeout, // hold 2 -> returns to Standby
            // Run 2: Start again -> 2 more clicks
            ScriptItem::Cmd(ControlCommand::Start),
            ScriptItem::Timeout, // hold 1
            ScriptItem::Timeout, // wait 1->2
            ScriptItem::Timeout, // hold 2 -> returns to Standby
            ScriptItem::Shutdown,
        ]);
        let cfg = config(MouseButton::Left, 100, Some(2));

        run_standby_session(&cfg, &mut backend, &clock).unwrap();
        assert_eq!(
            backend
                .events
                .iter()
                .filter(|e| matches!(e, Event::Press(_)))
                .count(),
            4
        );
        assert_eq!(*backend.events.last().unwrap(), Event::Shutdown);
    }

    #[test]
    fn stop_during_hold_defers_reply_until_after_release() {
        struct VerifyReplyAfterRelease {
            stop_rx: mpsc::Receiver<ControlResponse>,
            events: Vec<Event>,
        }

        impl InputBackend for VerifyReplyAfterRelease {
            fn press(&mut self, button: MouseButton) -> Result<(), RuclickError> {
                self.events.push(Event::Press(button));
                Ok(())
            }

            fn release(&mut self, button: MouseButton) -> Result<(), RuclickError> {
                // Reply must NOT have been sent before release() executes.
                assert!(
                    matches!(self.stop_rx.try_recv(), Err(mpsc::TryRecvError::Empty)),
                    "Stop reply was sent before backend.release() completed"
                );
                self.events.push(Event::Release(button));
                Ok(())
            }

            fn shutdown(&mut self) -> Result<(), RuclickError> {
                self.events.push(Event::Shutdown);
                Ok(())
            }
        }

        let (stop_tx, stop_rx) = mpsc::sync_channel(1);
        let mut backend = VerifyReplyAfterRelease {
            stop_rx,
            events: Vec::new(),
        };

        let (start_tx, _start_rx) = mpsc::sync_channel(1);

        struct HoldStopClock {
            origin: Instant,
            elapsed: Cell<Duration>,
            step: Cell<usize>,
            start_tx: Option<mpsc::SyncSender<ControlResponse>>,
            stop_tx: Option<mpsc::SyncSender<ControlResponse>>,
        }

        impl CommandClock for HoldStopClock {
            fn now(&self) -> Instant {
                self.origin + self.elapsed.get()
            }

            fn recv(&self) -> CommandPoll {
                let s = self.step.get();
                self.step.set(s + 1);
                if s == 0 {
                    CommandPoll::Command(RuntimeCommand::Control {
                        command: ControlCommand::Start,
                        reply: self.start_tx.as_ref().unwrap().clone(),
                    })
                } else {
                    CommandPoll::Command(RuntimeCommand::Shutdown)
                }
            }

            fn recv_timeout(&self, timeout: Duration) -> CommandPoll {
                let s = self.step.get();
                self.step.set(s + 1);
                if s == 1 {
                    // Stop arrives during the 5ms hold.
                    CommandPoll::Command(RuntimeCommand::Control {
                        command: ControlCommand::Stop,
                        reply: self.stop_tx.as_ref().unwrap().clone(),
                    })
                } else {
                    self.elapsed.set(self.elapsed.get() + timeout);
                    CommandPoll::Timeout
                }
            }
        }

        let clock = HoldStopClock {
            origin: Instant::now(),
            elapsed: Cell::new(Duration::ZERO),
            step: Cell::new(0),
            start_tx: Some(start_tx),
            stop_tx: Some(stop_tx),
        };
        let cfg = config(MouseButton::Left, 100, None);

        run_standby_session(&cfg, &mut backend, &clock).unwrap();
        assert_eq!(
            backend.events,
            vec![
                Event::Press(MouseButton::Left),
                Event::Release(MouseButton::Left),
                Event::Shutdown,
            ]
        );
        let stop_reply = backend
            .stop_rx
            .try_recv()
            .expect("Stop reply should be sent after release()");
        assert!(matches!(
            stop_reply,
            ControlResponse::Ok(s) if s.state == RuntimeState::Standby && s.clicks == 1
        ));
    }
}
