use std::process::ExitCode;
use thiserror::Error;

/// Domain errors for `ruclick`.
#[derive(Debug, Error)]
pub enum RuclickError {
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    #[error("invalid duration: {0}")]
    InvalidDuration(String),

    #[error(
        "uinput device not found at '{path}'; ensure the uinput kernel module is loaded (e.g., `sudo modprobe uinput`)"
    )]
    UinputMissing { path: String },

    #[error(
        "permission denied accessing '{path}': {detail}; configure udev access (e.g., `uaccess` or a dedicated `uinput` group) instead of running as root"
    )]
    PermissionDenied { path: String, detail: String },

    #[error("failed to create virtual uinput device: {0}")]
    DeviceCreationFailed(String),

    #[error("virtual device capability or classification failed: {0}")]
    DeviceCapabilityFailed(String),

    #[error("failed to emit button press event: {0}")]
    PressFailed(String),

    #[error("failed to emit button release event: {0}")]
    ReleaseFailed(String),

    #[error("{original}; additionally, release recovery failed during shutdown: {recovery}")]
    RecoveryFailed { original: String, recovery: String },

    #[error("failed to install Ctrl+C signal handler: {0}")]
    SignalHandlerFailed(String),

    #[error("invalid XDG_RUNTIME_DIR: {0}")]
    InvalidRuntimeDir(String),

    #[error("control socket error: {0}")]
    IpcServerFailed(String),

    #[error("control client error: {0}")]
    IpcClientFailed(String),
}

impl RuclickError {
    /// Returns the process exit code corresponding to this error category.
    ///
    /// Configuration and duration errors return `2`; runtime errors return `1`.
    pub fn exit_code(&self) -> ExitCode {
        match self {
            Self::InvalidConfig(_) | Self::InvalidDuration(_) => ExitCode::from(2),
            Self::UinputMissing { .. }
            | Self::PermissionDenied { .. }
            | Self::DeviceCreationFailed(_)
            | Self::DeviceCapabilityFailed(_)
            | Self::PressFailed(_)
            | Self::ReleaseFailed(_)
            | Self::RecoveryFailed { .. }
            | Self::SignalHandlerFailed(_)
            | Self::InvalidRuntimeDir(_)
            | Self::IpcServerFailed(_)
            | Self::IpcClientFailed(_) => ExitCode::from(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_distinguish_config_and_runtime_errors() {
        assert_eq!(
            RuclickError::InvalidConfig("bad".into()).exit_code(),
            ExitCode::from(2)
        );
        assert_eq!(
            RuclickError::InvalidDuration("bad".into()).exit_code(),
            ExitCode::from(2)
        );
        assert_eq!(
            RuclickError::UinputMissing {
                path: "/dev/uinput".into()
            }
            .exit_code(),
            ExitCode::from(1)
        );
        assert_eq!(
            RuclickError::PermissionDenied {
                path: "/dev/uinput".into(),
                detail: "denied".into(),
            }
            .exit_code(),
            ExitCode::from(1)
        );
    }
}
