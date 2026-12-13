use std::process::Command;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use evdev::{Device, EventType, KeyCode};
use ruclick::config::MouseButton;
use ruclick::input::InputBackend;
use ruclick::uinput::UinputMouse;

static UINPUT_TEST_LOCK: Mutex<()> = Mutex::new(());

fn inspect_device_classification(label: &str, include_rel_axes: bool) {
    let _guard = UINPUT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut mouse = UinputMouse::create_with_options(include_rel_axes)
        .expect("create virtual mouse (requires /dev/uinput access)");

    // Give udev and Hyprland time to discover and classify the new device.
    thread::sleep(Duration::from_millis(250));

    let nodes = mouse.enumerate_device_nodes().expect("enumerate dev nodes");
    println!("[{label}] dev nodes: {nodes:?}");
    assert!(!nodes.is_empty(), "expected at least one event dev node");

    let mut saw_id_input = false;
    let mut saw_id_input_mouse = false;
    for node in &nodes {
        let udev_out = Command::new("udevadm")
            .args(["info", "--query=property", "--name"])
            .arg(node)
            .output()
            .expect("run udevadm info");
        assert!(udev_out.status.success(), "udevadm info failed");
        let props = String::from_utf8_lossy(&udev_out.stdout);
        println!("[{label}] udev properties for {}:", node.display());
        for line in props.lines() {
            if line == "ID_INPUT=1" {
                saw_id_input = true;
            }
            if line == "ID_INPUT_MOUSE=1" {
                saw_id_input_mouse = true;
            }
            if line.starts_with("ID_INPUT") || line.starts_with("DEVNAME") {
                println!("  {line}");
            }
        }
    }

    assert!(saw_id_input, "[{label}] expected ID_INPUT=1 from udev");
    assert!(
        saw_id_input_mouse,
        "[{label}] expected ID_INPUT_MOUSE=1 from udev"
    );

    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        let hypr_out = Command::new("hyprctl")
            .arg("devices")
            .output()
            .expect("run hyprctl devices");
        assert!(hypr_out.status.success(), "hyprctl devices failed");
        let hypr = String::from_utf8_lossy(&hypr_out.stdout);
        assert!(
            hypr.contains("ruclick-virtual-mouse"),
            "[{label}] expected ruclick-virtual-mouse in `hyprctl devices`, got:\n{hypr}"
        );
    }

    mouse.shutdown().expect("shutdown virtual mouse");
}

#[test]
#[ignore = "requires /dev/uinput access on Linux"]
fn minimal_ev_key_device_classification() {
    inspect_device_classification("minimal-EV_KEY-only", false);
}

#[test]
#[ignore = "requires /dev/uinput access on Linux"]
fn rel_axes_capability_device_classification() {
    inspect_device_classification("with-REL_X_Y-cap", true);
}

#[test]
#[ignore = "requires /dev/uinput access on Linux"]
fn emit_left_right_middle_press_release_and_shutdown() {
    let _guard = UINPUT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut mouse = UinputMouse::create().expect("create virtual mouse");
    thread::sleep(Duration::from_millis(200));

    let nodes = mouse.enumerate_device_nodes().expect("enumerate dev nodes");
    assert!(!nodes.is_empty(), "expected at least one event dev node");

    let mut reader = match Device::open(&nodes[0]) {
        Ok(dev) => {
            dev.set_nonblocking(true)
                .expect("set nonblocking on event node");
            Some(dev)
        }
        Err(err) => {
            println!(
                "note: skipping event readback on {} ({err})",
                nodes[0].display()
            );
            None
        }
    };

    for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
        mouse.press(button).expect("press button");
        thread::sleep(Duration::from_millis(5));
        mouse.release(button).expect("release button");
        thread::sleep(Duration::from_millis(10));
    }

    if let Some(dev) = reader.as_mut() {
        thread::sleep(Duration::from_millis(20));
        let mut key_events = Vec::new();
        let mut rel_events = 0usize;
        for ev in dev.fetch_events().expect("fetch events from virtual node") {
            if ev.event_type() == EventType::KEY {
                key_events.push((ev.code(), ev.value()));
            } else if ev.event_type() == EventType::RELATIVE {
                rel_events += 1;
            }
        }
        assert_eq!(rel_events, 0, "expected zero EV_REL events");
        assert_eq!(
            key_events,
            vec![
                (KeyCode::BTN_LEFT.code(), 1),
                (KeyCode::BTN_LEFT.code(), 0),
                (KeyCode::BTN_RIGHT.code(), 1),
                (KeyCode::BTN_RIGHT.code(), 0),
                (KeyCode::BTN_MIDDLE.code(), 1),
                (KeyCode::BTN_MIDDLE.code(), 0),
            ],
            "expected exact press/release sequence on virtual event node"
        );
    }

    mouse.shutdown().expect("shutdown virtual mouse");
}

#[test]
#[ignore = "requires /dev/uinput access on Linux"]
fn drop_while_pressed_releases_and_cleans_up() {
    let _guard = UINPUT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut mouse = UinputMouse::create().expect("create virtual mouse");
    thread::sleep(Duration::from_millis(200));
    mouse.press(MouseButton::Left).expect("press left button");
    drop(mouse);
}

#[test]
#[ignore = "requires /dev/uinput access on Linux"]
fn subprocess_stops_gracefully_on_sigint() {
    let _guard = UINPUT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut child = Command::new(env!("CARGO_BIN_EXE_ruclick"))
        .args(["start", "--button", "left", "--interval", "100ms"])
        .spawn()
        .expect("spawn ruclick");

    thread::sleep(Duration::from_millis(300));
    let status = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT");
    assert!(status.success());

    let deadline = Instant::now() + Duration::from_secs(2);
    let exit_status = loop {
        if let Some(status) = child.try_wait().expect("poll child status") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("ruclick did not exit within 2s after SIGINT");
        }
        thread::sleep(Duration::from_millis(20));
    };

    assert!(
        exit_status.success(),
        "expected graceful exit on SIGINT, got {exit_status:?}"
    );

    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        let remove_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let hypr_out = Command::new("hyprctl")
                .arg("devices")
                .output()
                .expect("run hyprctl devices");
            let hypr = String::from_utf8_lossy(&hypr_out.stdout);
            if !hypr.contains("ruclick-virtual-mouse") {
                break;
            }
            if Instant::now() >= remove_deadline {
                panic!("virtual device still listed by Hyprland 2s after SIGINT shutdown");
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
#[ignore = "requires /dev/uinput access on Linux"]
fn standby_control_end_to_end_with_sigint() {
    let _guard = UINPUT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let runtime_dir =
        std::env::temp_dir().join(format!("ruclick-e2e-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(&runtime_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    let mut child = Command::new(env!("CARGO_BIN_EXE_ruclick"))
        .env("XDG_RUNTIME_DIR", &runtime_dir)
        .args([
            "start",
            "--standby",
            "--no-overlay",
            "--button",
            "left",
            "--interval",
            "100ms",
        ])
        .spawn()
        .expect("spawn ruclick --standby");

    let sock_path = runtime_dir.join("ruclick").join("control.sock");
    let sock_deadline = Instant::now() + Duration::from_secs(2);
    while !sock_path.exists() {
        if Instant::now() >= sock_deadline {
            let _ = child.kill();
            let _ = std::fs::remove_dir_all(&runtime_dir);
            panic!("control socket was not created within 2s");
        }
        thread::sleep(Duration::from_millis(20));
    }

    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        let hypr_out = Command::new("hyprctl")
            .arg("devices")
            .output()
            .expect("run hyprctl devices");
        let hypr = String::from_utf8_lossy(&hypr_out.stdout);
        assert!(
            hypr.contains("ruclick-virtual-mouse"),
            "expected ruclick-virtual-mouse in Hyprland devices"
        );
    }

    let run_ctrl = |args: &[&str]| -> String {
        let mut cmd_args = vec!["control"];
        cmd_args.extend_from_slice(args);
        let out = Command::new(env!("CARGO_BIN_EXE_ruclick"))
            .env("XDG_RUNTIME_DIR", &runtime_dir)
            .args(&cmd_args)
            .output()
            .expect("run ruclick control");
        assert!(
            out.status.success(),
            "ruclick control {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };

    let status_out = run_ctrl(&["status"]);
    assert!(status_out.contains("state: standby"));
    assert!(status_out.contains("interval: 100ms"));

    assert!(run_ctrl(&["start"]).contains("OK state=running"));
    assert!(run_ctrl(&["speed-up"]).contains("interval_ms=80"));
    assert!(run_ctrl(&["speed-up"]).contains("interval_ms=64"));
    assert!(run_ctrl(&["speed-down"]).contains("interval_ms=80"));
    assert!(run_ctrl(&["stop"]).contains("OK state=standby"));
    assert!(run_ctrl(&["start"]).contains("OK state=running"));

    let kill_status = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT");
    assert!(kill_status.success());

    let exit_deadline = Instant::now() + Duration::from_secs(2);
    let exit_status = loop {
        if let Some(st) = child.try_wait().expect("poll child") {
            break st;
        }
        if Instant::now() >= exit_deadline {
            let _ = child.kill();
            let _ = std::fs::remove_dir_all(&runtime_dir);
            panic!("ruclick --standby did not exit within 2s after SIGINT");
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert!(exit_status.success());
    assert!(
        !sock_path.exists(),
        "control socket should be removed on exit"
    );

    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        let remove_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let hypr_out = Command::new("hyprctl")
                .arg("devices")
                .output()
                .expect("run hyprctl devices");
            let hypr = String::from_utf8_lossy(&hypr_out.stdout);
            if !hypr.contains("ruclick-virtual-mouse") {
                break;
            }
            if Instant::now() >= remove_deadline {
                let _ = std::fs::remove_dir_all(&runtime_dir);
                panic!("virtual device still listed by Hyprland 2s after SIGINT shutdown");
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    let _ = std::fs::remove_dir_all(&runtime_dir);
}
