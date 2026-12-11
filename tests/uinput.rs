use std::process::Command;
use std::thread;
use std::time::Duration;

use ruclick::config::MouseButton;
use ruclick::input::InputBackend;
use ruclick::uinput::UinputMouse;

fn inspect_device_classification(label: &str, include_rel_axes: bool) {
    let mut mouse = UinputMouse::create_with_options(include_rel_axes)
        .expect("create virtual mouse (requires /dev/uinput access)");

    // Give udev and Hyprland time to discover and classify the new device.
    thread::sleep(Duration::from_millis(250));

    let nodes = mouse.enumerate_device_nodes().expect("enumerate dev nodes");
    println!("[{label}] dev nodes: {nodes:?}");
    assert!(!nodes.is_empty(), "expected at least one event dev node");

    for node in &nodes {
        let udev_out = Command::new("udevadm")
            .args(["info", "--query=property", "--name"])
            .arg(node)
            .output()
            .expect("run udevadm info");
        let props = String::from_utf8_lossy(&udev_out.stdout);
        println!("[{label}] udev properties for {}:", node.display());
        for line in props.lines() {
            if line.starts_with("ID_INPUT") || line.starts_with("DEVNAME") {
                println!("  {line}");
            }
        }
    }

    if let Ok(hypr_out) = Command::new("hyprctl").arg("devices").output() {
        let hypr = String::from_utf8_lossy(&hypr_out.stdout);
        println!("[{label}] hyprctl devices (matching ruclick):");
        for line in hypr.lines() {
            if line.contains("ruclick") {
                println!("  {line}");
            }
        }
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
    let mut mouse = UinputMouse::create().expect("create virtual mouse");
    thread::sleep(Duration::from_millis(200));

    for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
        mouse.press(button).expect("press button");
        thread::sleep(Duration::from_millis(5));
        mouse.release(button).expect("release button");
        thread::sleep(Duration::from_millis(10));
    }

    mouse.shutdown().expect("shutdown virtual mouse");
}

#[test]
#[ignore = "requires /dev/uinput access on Linux"]
fn drop_while_pressed_releases_and_cleans_up() {
    let mut mouse = UinputMouse::create().expect("create virtual mouse");
    thread::sleep(Duration::from_millis(200));
    mouse.press(MouseButton::Left).expect("press left button");
    drop(mouse);
}

#[test]
#[ignore = "requires /dev/uinput access on Linux"]
fn subprocess_stops_gracefully_on_sigint() {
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

    let exit_status = child.wait().expect("wait for ruclick");
    assert!(
        exit_status.success(),
        "expected graceful exit on SIGINT, got {exit_status:?}"
    );
}
