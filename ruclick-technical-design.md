# ruclick — Technical Design v2

**Status:** Revised draft — pending Phase 0 approval  
**Target version:** `0.1.0`  
**Language:** Rust  
**Platform:** Linux  
**Primary desktop target:** Hyprland / Wayland  
**Operating mode:** Repeated clicks at the current pointer position  
**Input backend:** Linux `uinput`, accessed through Rust  
**Interface:** CLI

> This document is a design and review baseline, not an authorization to begin implementation. Complete Phase 0 and explicitly approve the resulting decisions before Phase 1.

---

## 1. Purpose

`ruclick` is a small native Linux autoclick utility. It runs as a foreground process and is controlled through a command-line interface.

Its primary behavior is to repeatedly emit mouse-button press/release events through a virtual input device. It must not read, lock, or change pointer coordinates and must not emit pointer-motion events.

The initial target is Hyprland on Wayland. The design should remain small, predictable, testable, and easy to maintain.

### Core goals

- Click at the pointer's current position.
- Do not move the pointer or specify X/Y coordinates.
- Support left, right, and middle mouse buttons.
- Support a click interval, finite count, and initial delay.
- Stop safely on `Ctrl+C`.
- Use Linux `uinput` directly through a Rust library.
- Avoid external runtime executables such as `ydotool`.
- Keep one scheduler and one virtual device in the MVP.

## 2. Scope

### 2.1 MVP includes

- CLI command to start autoclicking.
- `left`, `right`, and `middle` button selection.
- Human-readable duration parsing.
- Finite click count or unlimited operation when count is omitted.
- Initial delay.
- Linux virtual input device using `uinput`.
- Monotonic-clock scheduler.
- Cancellation and graceful shutdown.
- Explicit press/release state tracking and recovery.
- Permission checks and actionable errors.
- Unit tests that do not require a real uinput device.
- Linux integration and manual Hyprland tests.

### 2.2 Explicitly out of scope

- GUI, TUI, or tray application.
- Global hotkeys, pause/resume, or a background daemon.
- IPC or remote control.
- Macro recording/playback.
- Coordinate-based automation.
- Pointer movement or scrolling.
- Randomized intervals.
- Multiple devices or concurrent schedulers.
- Plugin systems or complex configuration.
- Automatic system permission changes.

Any scope expansion requires a separate design decision after the MVP is stable.

## 3. Cursor-mode behavior and Wayland model

### 3.1 Current-pointer semantics

The application does not need to know the pointer coordinates. It emits only mouse-button events through a virtual input device. The compositor is responsible for maintaining pointer position and routing pointer-button events.

The intended behavior is that each click is delivered at the pointer position current when the compositor processes that event. If the physical mouse moves while autoclicking, subsequent clicks should follow the updated pointer position.

This is an expected behavior to verify on the actual Hyprland setup, not an assumption that may be treated as proven merely because a write to `/dev/uinput` succeeded.

### 3.2 Device capabilities: registration versus emitted events

Do not conflate a device's registered capabilities with the events the application actually emits.

The MVP must register the minimum capabilities needed for the virtual device to be recognized as a pointer by the Linux input stack and Hyprland. It must emit only button press/release events and synchronization as required by the selected library.

**Do not make `EV_REL`, `REL_X`, or `REL_Y` a mandatory capability solely on the basis of the initial review claim.** The exact classification behavior depends on the udev rules, libinput version, device capabilities, and compositor integration. In particular, the systemd `input_id` classification logic must be checked against the actual version in the target environment.

Phase 2 must test a minimal virtual device with `EV_KEY` and the required `BTN_*` codes. Inspect its udev properties and libinput classification. If the minimal device is not recognized as a pointer, investigate the exact missing requirement. Only then consider registering `EV_REL` (`REL_X`, `REL_Y`) as capabilities.

If `EV_REL` capabilities are registered as a compatibility measure, the application must still never emit `REL_X` or `REL_Y` events. No pointer movement is part of the product behavior.

### 3.3 Event sequence

A click consists of two separate event submissions:

1. Button press (`value = 1`).
2. Wait for the configured internal hold duration.
3. Button release (`value = 0`).

The library may append `SYN_REPORT` automatically to each submitted event batch. Verify the exact API contract for the pinned `evdev` version. Do not add duplicate synchronization events.

Do not submit press and release together in one batch if doing so could make the click effectively zero-duration from the consumer's perspective.

## 4. Input backend and `uinput`

Linux `uinput` allows userspace to create a virtual input device. The proposed backend is the Rust `evdev` crate, subject to Phase 0 verification of its current API and behavior.

### 4.1 Required button capabilities

The virtual device must support:

- `EV_KEY`
- `BTN_LEFT`
- `BTN_RIGHT`
- `BTN_MIDDLE`

Any additional capability must be justified by observed requirements and documented. The application must not emit movement, absolute-position, keyboard, or scroll events in the MVP.

### 4.2 Device lifecycle

- Check whether `/dev/uinput` exists and is accessible.
- Create one virtual device at startup.
- Reuse it for all clicks.
- Destroy it during orderly shutdown.
- Do not recreate it per click.
- Report initialization and permission failures clearly.
- Do not change host permissions automatically.

### 4.3 Device initialization and settling

`UI_DEV_CREATE` makes the virtual device available to the kernel, but userspace components such as udev, libinput, and the compositor may need time to discover and process it.

The application therefore needs a startup readiness/settling policy between successful device creation and the first click.

For the MVP, use a **provisional cancellable settling delay of 200 ms** after device creation. This is a conservative initial test value, not a universal guarantee or a claim that all systems require exactly 200 ms.

During Phase 2:

- Measure whether the device is visible to the input stack.
- Verify the udev properties and libinput classification.
- Test whether an immediate click is dropped.
- Test several settling values on the target Hyprland environment.
- Keep the delay bounded and cancellable.
- Change the provisional value if evidence supports a different default.

Do not add a complex udev-monitoring dependency or readiness daemon unless testing demonstrates that a fixed settling policy is insufficient.

The user-provided `--delay` is separate: it begins after device initialization/settling and is an intentional user-requested delay before the first click.

## 5. Permission and security

Access to `/dev/uinput` should be granted narrowly. Do not recommend adding the user to the broad `input` group as the default solution: that group can also grant access to physical input event devices and may expose sensitive keystrokes or input activity.

Preferred options to evaluate for Arch Linux:

1. A dedicated `uinput` group with access limited to `/dev/uinput`.
2. A `TAG+="uaccess"` udev rule for the active local seat, if it behaves correctly for the target system and session.

A possible dedicated-group rule to validate on the target distribution is:

```udev
KERNEL=="uinput", SUBSYSTEM=="misc", GROUP="uinput", MODE="0660"
```

Do not blindly add `OPTIONS+="static_node=uinput"` or assume it is required. Verify the device node creation behavior and the distribution's udev conventions first.

Documentation must explain the security implications and exact setup steps. The application must never create or modify udev rules, groups, or permissions automatically.

Running the entire application with `sudo` is not the default workaround. If permissions are incorrect, show a clear diagnostic and point to the documented setup.

## 6. CLI contract

Proposed commands:

```bash
# Help
ruclick --help

# Left click every 100 ms, until stopped
ruclick start --button left --interval 100ms

# Right click every 500 ms
ruclick start --button right --interval 500ms

# Middle click 100 times
ruclick start --button middle --interval 200ms --count 100

# Wait 2 seconds before the first click
ruclick start --button left --interval 100ms --delay 2s
```

### 6.1 Parameters and locked MVP semantics

| Parameter | Default | Semantics |
|---|---:|---|
| `--button` | `left` | `left`, `right`, or `middle` |
| `--interval` | `100ms` | Target time between the start of consecutive presses |
| `--count` | Omitted = unlimited | Number of clicks; omission means unlimited |
| `--delay` | `0ms` | User-requested wait before the first click, after device settling |

**`--count 0` is invalid.** Reject it during configuration validation with an actionable message. Unlimited operation is represented only by omitting `--count`.

**Minimum interval: `10ms`.** Reject smaller values in the MVP. This is a conservative product limit, not a real-time guarantee. Linux desktop scheduling and compositor processing can introduce jitter. Revisit the limit only with measured evidence and a separate decision.

### 6.2 Hold duration

Use a fixed **5 ms press-to-release hold duration** for the MVP. Since the minimum interval is 10 ms, the hold is shorter than the interval and leaves time before the next press.

The hold duration is an internal implementation constant in the MVP, not a user-facing CLI option. It must be cancellable, and release must still be attempted if cancellation arrives during the hold.

The actual duration may exceed 5 ms because ordinary Linux scheduling is not real-time. Document this limitation.

### 6.3 Duration parsing

Support a small, explicit set of units, for example:

- `us` for microseconds
- `ms` for milliseconds
- `s` for seconds

Reject zero, negative, malformed, overflowing, or unsupported durations. Keep parsing and validation deterministic. A small internal parser is acceptable if it remains easy to test; do not add a duration crate solely for this narrow format without a clear benefit.

## 7. Dependencies and Rust baseline

Candidate dependencies:

| Crate | Purpose | Decision |
|---|---|---|
| `evdev` | Linux input and virtual uinput device | Primary backend candidate |
| `clap` | CLI parsing | Use |
| `ctrlc` | Ctrl+C handling | Use unless Phase 0 identifies a better minimal approach |
| `thiserror` | Error definitions | Optional; retain if it improves clarity |

Do not add `humantime` for the MVP if the accepted duration grammar remains limited to `us`, `ms`, and `s`; use a small tested parser instead.

### 7.1 Proposed Cargo baseline

```toml
[package]
name = "ruclick"
version = "0.1.0"
edition = "2024"
rust-version = "1.85"

[dependencies]
evdev = "0.13.2"
clap = { version = "4", features = ["derive"] }
ctrlc = "3"
thiserror = "2"
```

These are proposed constraints based on the review, not a substitute for checking current crates.io metadata and documentation. Verify crate versions, MSRV, API, feature flags, and maintenance status during Phase 0. Commit `Cargo.lock` for the application.

For `evdev` 0.13, verify the actual API uses `KeyCode` and the current `VirtualDeviceBuilder`/`VirtualDevice` methods. Verify whether `emit()` appends `SYN_REPORT` and how write errors are represented. Do not copy API examples from older crate versions without checking.

Do not add Tokio, Enigo, Rdev, X11/Wayland client libraries, GTK, or Tauri to the MVP.

## 8. Project structure

Prefer a shallower structure for one Linux backend:

```text
ruclick/
├── Cargo.toml
├── Cargo.lock
├── README.md
├── LICENSE
├── src/
│   ├── main.rs
│   ├── cli.rs
│   ├── config.rs
│   ├── controller.rs
│   ├── scheduler.rs
│   ├── error.rs
│   ├── input.rs
│   └── uinput.rs
└── tests/
    ├── scheduler.rs
    └── controller.rs
```

Responsibilities:

| Module | Responsibility |
|---|---|
| `main.rs` | Program entry point and top-level orchestration |
| `cli.rs` | Argument definitions and help |
| `config.rs` | Parsed configuration and validation |
| `controller.rs` | Lifecycle, cancellation, and coordination |
| `scheduler.rs` | Deadline calculation, count, and click cadence |
| `input.rs` | Minimal input contract/test seam |
| `uinput.rs` | Linux `evdev` virtual device implementation |
| `error.rs` | Application error types and user-facing messages |

A minimal input trait or equivalent seam may be used to test scheduler/controller behavior with a fake backend. Do not create a generic backend framework for a single implementation.

If the trait adds more complexity than value, prefer a small concrete interface and test the scheduler's pure timing logic independently.

## 9. Scheduler and timing semantics

Use:

- `std::time::Instant` as the monotonic clock.
- One foreground execution flow for scheduler and event emission.
- A cancellation mechanism that can interrupt waits.
- Absolute deadlines rather than repeated uncorrected sleeps.

### 9.1 Interval definition

The interval is the target time from the start of press `N` to the start of press `N+1`.

Example:

```text
Target interval: 100 ms
Press 1:           0 ms
Release 1:         5 ms (target hold)
Press 2:         100 ms
Release 2:       105 ms (target hold)
Press 3:         200 ms
```

These are target times, not real-time guarantees.

### 9.2 Deadline policy

Use an absolute deadline based on `Instant` to avoid cumulative drift from adding work duration to every sleep.

Recommended policy:

1. Establish the first press deadline after device settling and user delay.
2. Emit press, wait for hold duration, then emit release.
3. Advance the next deadline by the configured interval.
4. If execution has missed one or more deadlines, do not emit a burst of catch-up clicks.
5. Skip missed slots and schedule the next click at a future deadline.

The exact missed-deadline calculation must be unit tested. It must guarantee that delayed execution never causes rapid catch-up bursts.

### 9.3 Cancellable waits

Do not implement cancellation by repeatedly polling with very short sleeps.

Use a wait mechanism that can be interrupted by the Ctrl+C notification, such as:

- `std::sync::mpsc::Receiver::recv_timeout`, or
- `std::sync::Condvar::wait_timeout` with a shared cancellation state.

The signal handler should perform only the minimal notification/state update supported by the chosen crate. It must not perform uinput I/O or complex cleanup. Cleanup happens in the normal control flow.

Choose one approach during implementation; do not combine multiple cancellation systems without a concrete need.

## 10. Button state, errors, and recovery

The implementation must track whether a button may be logically pressed.

### 10.1 Invariants

1. A successful press must be followed by a release attempt.
2. Do not start another click while the previous click may still be pressed.
3. A press error stops the scheduler.
4. A release error stops the scheduler.
5. If release fails, make one best-effort release attempt during shutdown.
6. Do not start new clicks after cancellation has been observed.
7. Cleanup errors must not silently replace or erase the original runtime error.
8. Destroy the virtual device after the release recovery attempt.

Track button state conservatively. If an event write returns an error, do not automatically assume that no part of the operation reached the device unless the crate/kernel contract proves that. The recovery path should attempt release when the state is uncertain.

### 10.2 Explicit shutdown and Drop

Prefer an explicit shutdown method that can return/report errors. A `Drop` implementation may provide a final best-effort safety net, but it must not be the only cleanup mechanism because `Drop` cannot conveniently report failures.

Verify the behavior of device destruction and kernel release semantics. Do not rely on device destruction as the sole release strategy.

### 10.3 Error categories

At minimum:

- `/dev/uinput` missing.
- Permission denied.
- Virtual device creation failure.
- Device capability/classification failure.
- Press write failure.
- Release write failure.
- Invalid CLI configuration.
- Invalid or overflowing duration.
- Cancellation/shutdown recovery failure.

Provide actionable diagnostics and consistent exit codes for normal completion, configuration errors, and runtime errors.

## 11. Lifecycle

Expected order:

```text
Parse CLI
   |
Validate configuration
   |
Check platform and /dev/uinput access
   |
Create virtual device
   |
Cancellable device settling delay
   |
Cancellable user-requested --delay
   |
Run scheduler
   |
Count reached / Ctrl+C / runtime error
   |
Stop scheduling new clicks
   |
Best-effort release if button state is pressed or uncertain
   |
Destroy virtual device
   |
Exit with appropriate status
```

The device settling delay and `--delay` are separate concepts. The former allows the input stack/compositor to discover the device; the latter is user-requested behavior.

Only one virtual device and one scheduler are active in the MVP.

## 12. Testing strategy

### 12.1 Unit tests

Unit tests must not require `/dev/uinput`. Use a fake backend or isolate pure configuration/timing logic.

Required cases:

- Parse supported duration units.
- Reject malformed, zero, negative, and overflowing durations.
- Validate supported buttons.
- Reject `--count 0`.
- Reject intervals below 10 ms.
- Finite count completes exactly once per requested click.
- Omitted count runs until cancellation.
- Initial delay is honored and cancellable.
- Device settling wait is cancellable.
- Cancellation while waiting prevents the next click.
- Press is followed by release.
- Press failure stops execution.
- Release failure stops execution and triggers recovery.
- No new click occurs after cancellation is observed.
- Missed deadlines do not produce catch-up bursts.
- Deadline progression does not accumulate ordinary work-duration drift.

Use an injectable clock/wait abstraction only if needed to make timing tests deterministic; avoid building a large time framework for the MVP.

### 12.2 Linux integration tests

Integration tests that require uinput should be separately marked or ignored by default in environments without the required device/permissions.

Test:

- Virtual device creation.
- Registered capabilities.
- Button event emission.
- `SYN_REPORT` behavior as provided by the library.
- Device destruction.
- Permission failures.
- Recovery behavior where it can be safely induced.

### 12.3 Hyprland acceptance tests

On the target Hyprland Wayland session:

| Test | Acceptance condition |
|---|---|
| Minimal device classification | udev identifies the virtual device as the expected pointer/input type |
| libinput visibility | `libinput debug-events` reports the device and button events as expected |
| Left click | Application receives a left click at current pointer location |
| Right click | Application receives a right click at current pointer location |
| Middle click | Application receives a middle click at current pointer location |
| Pointer moves during operation | Subsequent clicks follow the current pointer position |
| No motion events | ruclick does not emit pointer movement |
| Immediate startup | No unexplained first-click loss; settling policy is documented |
| Workspace switch | No crash or stuck button |
| 1,000-click finite run | Requested count is observed |
| Ctrl+C | Scheduler stops and button is released |
| Permission denied | Actionable error is shown |
| Release failure | Scheduler stops and recovery is attempted |

The device-classification test must explicitly compare the minimal `EV_KEY`/`BTN_*` device against any alternative that registers `REL_X`/`REL_Y`. Register relative-axis capabilities only if the test or authoritative platform behavior demonstrates that they are needed. Never emit relative movement events.

## 13. Initial system checks

On Arch Linux or a similar distribution:

```bash
ls -l /dev/uinput
lsmod | grep uinput
```

If the module is available but not loaded:

```bash
sudo modprobe uinput
```

Permanent module loading and permission configuration belong in user-facing installation documentation, not automatic application behavior.

For permissions, document the selected dedicated-group or `uaccess` approach after validating it on the target system. Do not instruct users to join the broad `input` group as the default.

## 14. Packaging

After MVP acceptance:

- README with usage, permission setup, limitations, and troubleshooting.
- Arch Linux PKGBUILD.
- Binary release for explicitly tested targets.
- Shell completion if useful.
- Document kernel, uinput, and compositor requirements.

Do not claim universal Wayland compatibility based solely on a successful Hyprland test.

## 15. Implementation phases and gates

### Phase 0 — Design verification and approval

Before coding:

- Verify current `evdev` API, version, MSRV, and uinput support.
- Verify `KeyCode`, builder methods, `emit()` behavior, and error semantics.
- Inspect the actual systemd `input_id` classification logic relevant to the target distribution.
- Verify libinput's udev requirements and Hyprland's device handling.
- Decide the minimum device capability based on source review and a small manual experiment.
- Decide and test the device settling policy.
- Validate the dedicated-group and/or `uaccess` permission setup.
- Confirm interval, hold, count, and cancellation semantics in this document.

**Gate:** No Phase 1 implementation until the owner approves the revised design and all blocking decisions have an evidence-backed resolution.

### Phase 1 — Foundation

- Initialize Cargo project.
- Set edition 2024 and `rust-version = "1.85"` if dependency verification confirms this baseline.
- Implement CLI parsing.
- Implement duration parser and configuration validation.
- Implement application errors and exit codes.
- Implement cancellation notification and cancellable wait primitive.

Acceptance:

- Help and version work.
- Invalid button, malformed duration, zero count, and sub-minimum interval are rejected.
- Unit tests cover parsing and validation.
- Ctrl+C notification is handled without doing I/O in the signal handler.

### Phase 2 — uinput backend and Hyprland proof

- Implement virtual mouse using the verified `evdev` API.
- Register the minimum proven capabilities.
- Implement separate press and release submissions.
- Implement device lifecycle and explicit shutdown.
- Implement permission diagnostics.
- Implement provisional 200 ms cancellable settling delay, then validate or revise it using observations.

Acceptance:

- One click for each supported button is observed on Hyprland.
- The pointer does not move.
- Device classification and libinput visibility are documented.
- Startup settling behavior is measured and documented.
- Permission setup works without broad `input` group access.

### Phase 3 — Scheduler and controller

- Implement absolute deadlines.
- Implement no-burst missed-deadline behavior.
- Implement 5 ms target hold.
- Implement finite and unlimited count.
- Implement cancellable waits.
- Implement pressed/uncertain state tracking and release recovery.

Acceptance:

- Scheduler unit tests pass.
- Finite count is correct.
- No catch-up burst occurs.
- Cancellation and error paths attempt release correctly.

### Phase 4 — Hardening

- Complete unit and integration coverage.
- Test partial/error behavior as far as the APIs permit.
- Test shutdown and device cleanup.
- Run the manual Hyprland acceptance suite.
- Test X11 only if it remains an explicit supported target.

Acceptance:

- Relevant automated tests pass.
- Manual results are recorded.
- Known limitations are documented.

### Phase 5 — Packaging

- Final README.
- Arch Linux PKGBUILD.
- Release binaries for tested targets.
- Shell completion if justified.

Acceptance:

- A user can install, configure access, run, and stop the application using documented steps.

## 16. Locked decisions for this revision

| Area | Decision |
|---|---|
| Project name | `ruclick` (working name) |
| Language | Rust |
| Platform | Linux |
| Primary desktop | Hyprland |
| Display protocol | Wayland |
| Mode | Current pointer position |
| Backend | Linux uinput |
| Library | `evdev` 0.13.2 candidate; verify before pinning |
| Interface | CLI |
| Process model | Foreground |
| Scheduler | `std::thread` + `Instant` |
| Async runtime | None |
| Count omitted | Unlimited |
| `--count 0` | Validation error |
| Minimum interval | 10 ms |
| Press hold target | 5 ms |
| Device settling | Provisional 200 ms, validate empirically |
| Device capability | Minimum `EV_KEY` + `BTN_*` first; verify classification; add `EV_REL` capability only if proven necessary |
| Movement emission | Never |
| Permissions | Dedicated `uinput` group or validated `uaccess`; not broad `input` group |
| Configuration | CLI arguments only |
| Architecture | Minimal modules |
| GUI/daemon | Out of MVP |

## 17. Required reviewer verification

The next reviewer should verify these points against current documentation and the target machine, not merely repeat this design:

1. Is `evdev` still the best maintained and sufficiently safe Rust option for uinput virtual-device creation?
2. What exact `evdev` version, MSRV, API, feature flags, and error behavior should be used?
3. Does a device registering only `EV_KEY` and `BTN_*` receive the correct udev classification and get accepted by libinput/Hyprland?
4. If not, what exact additional capability is required? Is registering `REL_X/Y` without emitting them sufficient?
5. Does Hyprland apply button events from the virtual device at the current pointer position without motion events?
6. What is the safest practical `/dev/uinput` permission setup on current Arch Linux: dedicated group or `uaccess`?
7. Is a fixed 200 ms settling delay sufficient in practice, and what evidence should acceptance testing collect?
8. Are 10 ms minimum interval and 5 ms hold suitable defaults for a general desktop autoclicker?
9. Is the proposed cancellation mechanism responsive without busy polling or unsafe signal-handler work?
10. Does the module layout and dependency set remain minimal and maintainable?

### Expected review output

- Overall assessment and approval status.
- Blockers, major findings, and minor findings.
- Evidence-backed source references with version/commit or access date.
- Recommended final capability registration and permission policy.
- Recommended startup settling policy.
- Confirmation or proposed changes to interval, hold, and cancellation semantics.
- Revised specification text where needed.
- Phase-by-phase implementation plan and acceptance criteria.

Do not begin implementation solely because this document exists. Phase 0 must be completed and the project owner must explicitly approve Phase 1.

## 18. Engineering principles

1. Research before implementation.
2. Correctness and input safety take priority over extreme click rates.
3. No new click after cancellation has been observed.
4. Every press has a release/recovery strategy.
5. One virtual device and one scheduler in the MVP.
6. Avoid dependencies and abstractions without demonstrated value.
7. Distinguish device capabilities from emitted events.
8. Treat compositor compatibility and startup timing as testable behavior, not assumptions.
9. Document Linux scheduling and Wayland limitations.
10. Each phase must meet its acceptance criteria before proceeding.
11. Keep unresolved design decisions explicit.
12. Obtain owner approval before moving from design to implementation.
