use std::io;
use std::path::Path;

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode, RelativeAxisCode};

use crate::config::MouseButton;
use crate::error::RuclickError;
use crate::input::InputBackend;

const UINPUT_PATH: &str = "/dev/uinput";
const VIRTUAL_DEVICE_NAME: &str = "ruclick-virtual-mouse";

/// Linux `uinput` virtual mouse backend using `evdev`.
pub struct UinputMouse {
    device: Option<VirtualDevice>,
    active_button: Option<MouseButton>,
}

impl UinputMouse {
    /// Creates a new virtual mouse device with minimal `EV_KEY` button capabilities.
    pub fn create() -> Result<Self, RuclickError> {
        Self::create_with_options(false)
    }

    /// Creates a virtual mouse device, optionally registering `REL_X`/`REL_Y` capabilities.
    ///
    /// Even when `include_rel_axes` is `true`, this backend never emits `EV_REL` events.
    pub fn create_with_options(include_rel_axes: bool) -> Result<Self, RuclickError> {
        if !Path::new(UINPUT_PATH).exists() {
            return Err(RuclickError::UinputMissing {
                path: UINPUT_PATH.to_string(),
            });
        }

        let mut keys = AttributeSet::<KeyCode>::new();
        keys.insert(KeyCode::BTN_LEFT);
        keys.insert(KeyCode::BTN_RIGHT);
        keys.insert(KeyCode::BTN_MIDDLE);

        let mut builder = VirtualDevice::builder()
            .map_err(map_uinput_open_error)?
            .name(VIRTUAL_DEVICE_NAME)
            .with_keys(&keys)
            .map_err(|e| RuclickError::DeviceCapabilityFailed(e.to_string()))?;

        if include_rel_axes {
            let mut rel_axes = AttributeSet::<RelativeAxisCode>::new();
            rel_axes.insert(RelativeAxisCode::REL_X);
            rel_axes.insert(RelativeAxisCode::REL_Y);
            builder = builder
                .with_relative_axes(&rel_axes)
                .map_err(|e| RuclickError::DeviceCapabilityFailed(e.to_string()))?;
        }

        let device = builder
            .build()
            .map_err(|e| RuclickError::DeviceCreationFailed(e.to_string()))?;

        Ok(Self {
            device: Some(device),
            active_button: None,
        })
    }

    /// Returns the sysfs/devnode paths exposed by the underlying virtual device, if available.
    pub fn enumerate_device_nodes(&mut self) -> io::Result<Vec<std::path::PathBuf>> {
        let Some(device) = self.device.as_mut() else {
            return Ok(Vec::new());
        };
        device
            .enumerate_dev_nodes_blocking()?
            .collect::<io::Result<Vec<_>>>()
    }

    fn emit_button(&mut self, button: MouseButton, value: i32) -> io::Result<()> {
        let device = self
            .device
            .as_mut()
            .ok_or_else(|| io::Error::other("virtual device has already been destroyed"))?;

        let event = InputEvent::new(EventType::KEY.0, button_to_keycode(button).code(), value);
        // `VirtualDevice::emit` appends `SYN_REPORT` automatically.
        device.emit(&[event])
    }
}

impl InputBackend for UinputMouse {
    fn press(&mut self, button: MouseButton) -> Result<(), RuclickError> {
        if self.active_button.is_some() {
            return Err(RuclickError::PressFailed(
                "cannot press button while previous button may still be pressed".to_string(),
            ));
        }

        // Conservatively mark the button as potentially pressed before emitting so
        // shutdown recovery attempts a release even if `emit` partially fails.
        self.active_button = Some(button);
        self.emit_button(button, 1)
            .map_err(|e| RuclickError::PressFailed(e.to_string()))
    }

    fn release(&mut self, button: MouseButton) -> Result<(), RuclickError> {
        self.emit_button(button, 0)
            .map_err(|e| RuclickError::ReleaseFailed(e.to_string()))?;
        self.active_button = None;
        Ok(())
    }

    fn shutdown(&mut self) -> Result<(), RuclickError> {
        let release_result = if let Some(button) = self.active_button {
            self.release(button)
        } else {
            Ok(())
        };

        // Always drop the virtual device even if release recovery failed.
        self.device.take();
        release_result
    }
}

impl Drop for UinputMouse {
    fn drop(&mut self) {
        if self.device.is_some() {
            let _ = self.shutdown();
        }
    }
}

fn button_to_keycode(button: MouseButton) -> KeyCode {
    match button {
        MouseButton::Left => KeyCode::BTN_LEFT,
        MouseButton::Right => KeyCode::BTN_RIGHT,
        MouseButton::Middle => KeyCode::BTN_MIDDLE,
    }
}

fn map_uinput_open_error(err: io::Error) -> RuclickError {
    match err.kind() {
        io::ErrorKind::NotFound => RuclickError::UinputMissing {
            path: UINPUT_PATH.to_string(),
        },
        io::ErrorKind::PermissionDenied => RuclickError::PermissionDenied {
            path: UINPUT_PATH.to_string(),
            detail: err.to_string(),
        },
        _ => RuclickError::DeviceCreationFailed(err.to_string()),
    }
}
