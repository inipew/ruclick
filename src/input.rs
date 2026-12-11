use crate::config::MouseButton;
use crate::error::RuclickError;

/// Minimal input backend contract for emitting mouse button events and shutting down safely.
pub trait InputBackend {
    /// Emits a button press event.
    fn press(&mut self, button: MouseButton) -> Result<(), RuclickError>;

    /// Emits a button release event.
    fn release(&mut self, button: MouseButton) -> Result<(), RuclickError>;

    /// Releases any potentially pressed button and destroys the underlying device.
    fn shutdown(&mut self) -> Result<(), RuclickError>;
}
