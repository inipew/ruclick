# ruclick

Lightweight native Linux CLI autoclicker written in Rust using Linux `uinput`, designed and tested for **Hyprland on Wayland**.

`ruclick` emits mouse-button press/release events (`left`, `right`, `middle`) at the compositor's current pointer position without reading coordinates, moving the pointer, or spawning external executables such as `ydotool`.

## Features

- Foreground CLI with `Ctrl+C` (`SIGINT`) graceful shutdown and automatic button-release recovery.
- `left`, `right`, and `middle` mouse button support.
- Monotonic-clock (`Instant`) absolute deadline scheduler with a no-burst missed-deadline policy.
- Deterministic duration parsing (`us`, `ms`, `s`), minimum interval of `10ms`, and fixed `5ms` press-to-release hold duration.
- Pure Rust `evdev` (`uinput`) backend with minimal `EV_KEY` + `BTN_*` capabilities.

## Requirements

- Linux kernel with the `uinput` module (`/dev/uinput`).
- Write access to `/dev/uinput` (see [Permissions](#permissions)).
- Rust `1.85+` (if building from source).

## Installation

### From source

```bash
cargo build --release
install -Dm755 target/release/ruclick ~/.local/bin/ruclick
install -Dm644 overlay/ruclick-overlay.qml ~/.local/share/ruclick/ruclick-overlay.qml
```

### Arch Linux (`PKGBUILD`)

A local `PKGBUILD` is included in the repository root:

```bash
makepkg -si
```

## Permissions

Running `ruclick` with `sudo` is **not** recommended. Instead, grant narrow access to `/dev/uinput` without adding your user to the broad `input` group (which exposes physical keyboard/mouse event devices).

First, verify `/dev/uinput` exists and the kernel module is loaded:

```bash
ls -l /dev/uinput
lsmod | grep uinput
# If not loaded:
sudo modprobe uinput
```

### Option 1: `uaccess` rule (recommended for local desktop sessions)

Create `/etc/udev/rules.d/80-ruclick-uinput.rules`:

```udev
KERNEL=="uinput", SUBSYSTEM=="misc", TAG+="uaccess"
```

### Option 2: Dedicated `uinput` group

Create a dedicated `uinput` group, add your user to it, and create `/etc/udev/rules.d/80-ruclick-uinput.rules`:

```bash
sudo groupadd -r uinput
sudo usermod -aG uinput "$USER"
```

```udev
KERNEL=="uinput", SUBSYSTEM=="misc", GROUP="uinput", MODE="0660"
```

*(If your setup requires permissions to be applied to the static node before the `uinput` module is loaded, you can append `, OPTIONS+="static_node=uinput"` to either rule after verifying it on your distribution.)*

Reload udev rules (and log out/in if using group membership):

```bash
sudo udevadm control --reload-rules
sudo udevadm trigger --sysname-match=uinput
```

## Usage

```bash
# Show help or version
ruclick --help
ruclick --version

# Left click every 100 ms until Ctrl+C
ruclick start --button left --interval 100ms

# Right click every 500 ms
ruclick start --button right --interval 500ms

# Middle click 100 times
ruclick start --button middle --interval 200ms --count 100

# Wait 2 seconds before the first click
ruclick start --button left --interval 100ms --delay 2s

# Start in standby mode (controlled via `ruclick control` / Hyprland keybinds)
ruclick start --standby --button left --interval 100ms
```

### Standby & Hotkey Control (`ruclick control`)

Start `ruclick` in standby mode (`ruclick start --standby`), then control it via `$XDG_RUNTIME_DIR/ruclick/control.sock` without restarting the process:

```bash
ruclick control start       # Start clicking
ruclick control stop        # Stop clicking and return to standby
ruclick control speed-up    # Decrease interval by 20% (min 10ms)
ruclick control speed-down  # Increase interval by 25% (inverse of 20% speed-up)
ruclick control status      # Show current state, button, interval, and speed
```

Example `~/.config/hypr/hyprland.conf` keybinds:

```ini
bind = SUPER, F6, exec, ruclick control start
bind = SUPER, F7, exec, ruclick control stop
bind = SUPER, F8, exec, ruclick control speed-up
bind = SUPER, F9, exec, ruclick control speed-down
```

Press `Ctrl+C` in the `ruclick start --standby` terminal to release any active button, destroy the virtual device, remove the control socket, and exit.

### Options (`ruclick start`)

| Option | Default | Description |
|---|---|---|
| `--button` | `left` | Mouse button: `left`, `right`, or `middle` |
| `--interval` | `100ms` | Target time between click starts (`>= 10ms`; units: `us`, `ms`, `s`) |
| `--count` | Unlimited | Finite click count (`>= 1`; omit for unlimited until stopped) |
| `--delay` | `0ms` | User wait before the first click, after virtual device settling |
| `--standby` | `false` | Wait in standby for `ruclick control` commands over Unix socket |

### Exit Codes

- `0`: Normal completion or graceful `Ctrl+C` stop.
- `1`: Runtime or `/dev/uinput` permission/device error.
- `2`: Invalid CLI arguments, configuration, or duration.

## Limitations & Verification Scope

- **Scheduling & jitter:** Standard Linux desktop scheduling and Wayland compositors are not real-time; actual intervals and the internal `5ms` hold duration may experience jitter under load.
- **Compositor support:** Automated `uinput` classification (`ID_INPUT_MOUSE=1`), `hyprctl devices` registration/removal, kernel event readback (`BTN_LEFT`/`BTN_RIGHT`/`BTN_MIDDLE` with `0` `EV_REL` events), and end-to-end `--standby` + `ruclick control` + `SIGINT` socket/device cleanup have been tested on Arch Linux with Hyprland (`0.57.2`). End-to-end GUI application behavior (moving the physical pointer during clicks, workspace switching, and 1,000-click runs inside target apps, as well as triggering keybinds via Hyprland shortcuts) remains a manual acceptance check. Universal compatibility across other Wayland compositors or X11 is not claimed without testing.
- **Startup settling:** Includes a `200ms` cancellable settling delay after creating `/dev/uinput` so `udev` and the compositor can bind the virtual pointer before the first click.

## Troubleshooting

- **`uinput device not found at '/dev/uinput'`**: Run `sudo modprobe uinput` (or configure `/etc/modules-load.d/uinput.conf`).
- **`permission denied accessing '/dev/uinput'`**: Configure one of the udev rules in [Permissions](#permissions) and reload `udevadm`.
- **Running tests**:
  - `cargo test` runs all unit, CLI, scheduler, and controller tests without requiring `/dev/uinput`.
  - `cargo test --test uinput -- --ignored` runs Linux `/dev/uinput` integration tests.
