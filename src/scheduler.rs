use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::config::{ClickConfig, HOLD_DURATION};
use crate::controller::{CancelSignal, WaitOutcome};
use crate::error::RuclickError;
use crate::input::InputBackend;
use crate::runtime::{
    ControlCommand, ControlResponse, RuntimeCommand, RuntimeController, RuntimeState,
};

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

/// Result of polling a command source with or without a timeout.
#[derive(Debug)]
pub enum CommandPoll {
    Command(RuntimeCommand),
    Timeout,
    Disconnected,
}

/// Minimal monotonic clock and command-channel abstraction for the dynamic scheduler.
pub trait CommandClock {
    fn now(&self) -> Instant;
    fn recv(&self) -> CommandPoll;
    fn recv_timeout(&self, timeout: Duration) -> CommandPoll;
}

/// Production `CommandClock` backed by `std::sync::mpsc::Receiver` and `Instant::now()`.
pub struct MpscClock {
    rx: Receiver<RuntimeCommand>,
}

impl MpscClock {
    pub fn new(rx: Receiver<RuntimeCommand>) -> Self {
        Self { rx }
    }
}

impl CommandClock for MpscClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn recv(&self) -> CommandPoll {
        match self.rx.recv() {
            Ok(cmd) => CommandPoll::Command(cmd),
            Err(_) => CommandPoll::Disconnected,
        }
    }

    fn recv_timeout(&self, timeout: Duration) -> CommandPoll {
        match self.rx.recv_timeout(timeout) {
            Ok(cmd) => CommandPoll::Command(cmd),
            Err(RecvTimeoutError::Timeout) => CommandPoll::Timeout,
            Err(RecvTimeoutError::Disconnected) => CommandPoll::Disconnected,
        }
    }
}

enum HoldResult {
    Completed,
    Stopped(Vec<std::sync::mpsc::SyncSender<ControlResponse>>),
    Shutdown,
}

/// Waits for `duration` while processing incoming control commands.
///
/// If `allow_state_change` is `false` (e.g., during the 5ms hold), `Stop` is recorded
/// and its reply sender is deferred so `release()` completes before the client receives `OK`;
/// speed/status commands are still answered immediately.
fn wait_for_duration_with_commands<C: CommandClock>(
    clock: &C,
    runtime: &mut RuntimeController,
    duration: Duration,
    allow_state_change: bool,
) -> Result<(HoldResult, bool), RuclickError> {
    if duration.is_zero() {
        return Ok((HoldResult::Completed, false));
    }

    let deadline = clock.now().checked_add(duration).ok_or_else(|| {
        RuclickError::InvalidDuration("wait duration overflows monotonic clock".to_string())
    })?;
    let mut interval_changed = false;
    let mut deferred_stops = Vec::new();

    loop {
        let now = clock.now();
        if now >= deadline {
            return if deferred_stops.is_empty() {
                Ok((HoldResult::Completed, interval_changed))
            } else {
                Ok((HoldResult::Stopped(deferred_stops), interval_changed))
            };
        }

        let remaining = deadline.saturating_duration_since(now);
        match clock.recv_timeout(remaining) {
            CommandPoll::Timeout => {
                return if deferred_stops.is_empty() {
                    Ok((HoldResult::Completed, interval_changed))
                } else {
                    Ok((HoldResult::Stopped(deferred_stops), interval_changed))
                };
            }
            CommandPoll::Disconnected => {
                runtime.request_shutdown();
                for reply in deferred_stops {
                    let _ = reply.send(ControlResponse::Err {
                        reason: "shutting_down".to_string(),
                    });
                }
                return Ok((HoldResult::Shutdown, interval_changed));
            }
            CommandPoll::Command(RuntimeCommand::Shutdown) => {
                runtime.request_shutdown();
                for reply in deferred_stops {
                    let _ = reply.send(ControlResponse::Err {
                        reason: "shutting_down".to_string(),
                    });
                }
                return Ok((HoldResult::Shutdown, interval_changed));
            }
            CommandPoll::Command(RuntimeCommand::Control { command, reply }) => {
                if !allow_state_change && command == ControlCommand::Stop {
                    runtime.apply_command(ControlCommand::Stop);
                    deferred_stops.push(reply);
                    continue;
                }

                let prev_interval = runtime.interval();
                let resp = runtime.apply_command(command);
                let _ = reply.send(resp);

                if runtime.interval() != prev_interval {
                    interval_changed = true;
                    if allow_state_change {
                        return Ok((HoldResult::Completed, true));
                    }
                }

                if runtime.state() == RuntimeState::Standby && allow_state_change {
                    return Ok((HoldResult::Stopped(Vec::new()), interval_changed));
                }
            }
        }
    }
}

/// Runs the standby/hotkey-controlled runtime loop using a single scheduler and backend.
pub fn run_standby_session<B: InputBackend, C: CommandClock>(
    config: &ClickConfig,
    backend: &mut B,
    clock: &C,
) -> Result<(), RuclickError> {
    let mut runtime = RuntimeController::new(config);
    let target_count = config.count.map(|n| n.get());

    let loop_result: Result<(), RuclickError> = (|| {
        'outer: loop {
            match runtime.state() {
                RuntimeState::ShuttingDown => break Ok(()),
                RuntimeState::Standby => match clock.recv() {
                    CommandPoll::Disconnected | CommandPoll::Command(RuntimeCommand::Shutdown) => {
                        runtime.request_shutdown();
                        break Ok(());
                    }
                    CommandPoll::Timeout => continue,
                    CommandPoll::Command(RuntimeCommand::Control { command, reply }) => {
                        let resp = runtime.apply_command(command);
                        let _ = reply.send(resp);

                        if runtime.state() == RuntimeState::Running {
                            let (delay_res, _) = wait_for_duration_with_commands(
                                clock,
                                &mut runtime,
                                config.delay,
                                true,
                            )?;
                            match delay_res {
                                HoldResult::Shutdown => break Ok(()),
                                HoldResult::Stopped(_) => continue 'outer,
                                HoldResult::Completed => {}
                            }
                        }
                    }
                },
                RuntimeState::Running => {
                    let mut clicks_in_run: u64 = 0;
                    let mut deadline = clock.now();
                    let mut last_click_started = deadline;

                    loop {
                        if let Some(limit) = target_count
                            && clicks_in_run >= limit
                        {
                            runtime.finish_run_to_standby();
                            continue 'outer;
                        }

                        let now = clock.now();
                        if deadline > now {
                            let (wait_res, speed_changed) = wait_for_duration_with_commands(
                                clock,
                                &mut runtime,
                                deadline.saturating_duration_since(now),
                                true,
                            )?;
                            match wait_res {
                                HoldResult::Shutdown => break 'outer Ok(()),
                                HoldResult::Stopped(_) => continue 'outer,
                                HoldResult::Completed => {
                                    if speed_changed {
                                        deadline = last_click_started
                                            .checked_add(runtime.interval())
                                            .ok_or_else(|| {
                                                RuclickError::InvalidDuration(
                                                    "scheduler deadline overflows monotonic clock"
                                                        .to_string(),
                                                )
                                            })?;
                                        continue;
                                    }
                                }
                            }
                        }

                        if runtime.state() != RuntimeState::Running {
                            continue 'outer;
                        }

                        last_click_started = clock.now();
                        backend.press(config.button)?;

                        let (hold_res, speed_changed_during_hold) =
                            wait_for_duration_with_commands(
                                clock,
                                &mut runtime,
                                HOLD_DURATION,
                                false,
                            )?;
                        let release_res = backend.release(config.button);
                        if let Err(err) = release_res {
                            if let HoldResult::Stopped(replies) = hold_res {
                                for reply in replies {
                                    let _ = reply.send(ControlResponse::Err {
                                        reason: "release_failed".to_string(),
                                    });
                                }
                            }
                            return Err(err);
                        }
                        clicks_in_run += 1;
                        runtime.record_click();

                        match hold_res {
                            HoldResult::Shutdown => break 'outer Ok(()),
                            HoldResult::Stopped(replies) => {
                                let resp = ControlResponse::Ok(runtime.status());
                                for reply in replies {
                                    let _ = reply.send(resp.clone());
                                }
                                continue 'outer;
                            }
                            HoldResult::Completed => {
                                if runtime.state() == RuntimeState::Standby {
                                    continue 'outer;
                                }
                            }
                        }

                        if let Some(limit) = target_count
                            && clicks_in_run >= limit
                        {
                            runtime.finish_run_to_standby();
                            continue 'outer;
                        }

                        deadline = if speed_changed_during_hold {
                            last_click_started.checked_add(runtime.interval()).ok_or_else(|| {
                                RuclickError::InvalidDuration(
                                    "scheduler deadline overflows monotonic clock".to_string(),
                                )
                            })?
                        } else {
                            next_deadline(deadline, runtime.interval(), clock.now())?
                        };
                    }
                }
            }
        }
    })();

    let shutdown_result = backend.shutdown();
    match (loop_result, shutdown_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(orig), Ok(())) => Err(orig),
        (Ok(()), Err(rec)) => Err(rec),
        (Err(orig), Err(rec)) => Err(RuclickError::RecoveryFailed {
            original: orig.to_string(),
            recovery: rec.to_string(),
        }),
    }
}
