use std::fs::{self, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::num::NonZeroU64;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::config::MouseButton;
use crate::error::RuclickError;
use crate::runtime::{
    ControlCommand, ControlResponse, RuntimeCommand, RuntimeState, RuntimeStatus,
};

const MAX_REQUEST_BYTES: usize = 64;
const IO_TIMEOUT: Duration = Duration::from_secs(1);

/// Resolves and validates `$XDG_RUNTIME_DIR/ruclick/control.sock`.
pub fn resolve_socket_path() -> Result<PathBuf, RuclickError> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| {
        RuclickError::InvalidRuntimeDir(
            "XDG_RUNTIME_DIR is not set; cannot create or locate control socket".to_string(),
        )
    })?;

    if runtime_dir.is_empty() {
        return Err(RuclickError::InvalidRuntimeDir(
            "XDG_RUNTIME_DIR is empty".to_string(),
        ));
    }

    let base = PathBuf::from(runtime_dir);
    if !base.is_absolute() {
        return Err(RuclickError::InvalidRuntimeDir(format!(
            "XDG_RUNTIME_DIR '{}' must be an absolute path",
            base.display()
        )));
    }

    let meta = fs::metadata(&base).map_err(|e| {
        RuclickError::InvalidRuntimeDir(format!(
            "cannot access XDG_RUNTIME_DIR '{}': {e}",
            base.display()
        ))
    })?;
    if !meta.is_dir() {
        return Err(RuclickError::InvalidRuntimeDir(format!(
            "XDG_RUNTIME_DIR '{}' is not a directory",
            base.display()
        )));
    }
    if (meta.permissions().mode() & 0o022) != 0 {
        return Err(RuclickError::InvalidRuntimeDir(format!(
            "XDG_RUNTIME_DIR '{}' is group/world writable",
            base.display()
        )));
    }

    Ok(base.join("ruclick").join("control.sock"))
}

/// Unix domain socket control server for `ruclick start --standby`.
pub struct ControlServer {
    socket_path: PathBuf,
    socket_identity: (u64, u64),
    stop_flag: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
}

impl ControlServer {
    /// Binds `$XDG_RUNTIME_DIR/ruclick/control.sock` and starts the listener thread.
    pub fn bind_default(cmd_tx: Sender<RuntimeCommand>) -> Result<Self, RuclickError> {
        let socket_path = resolve_socket_path()?;
        Self::bind_at(socket_path, cmd_tx)
    }

    /// Binds a Unix socket at `socket_path` (creating its parent dir with `0700`) and spawns the listener.
    pub fn bind_at(
        socket_path: PathBuf,
        cmd_tx: Sender<RuntimeCommand>,
    ) -> Result<Self, RuclickError> {
        let parent = socket_path.parent().ok_or_else(|| {
            RuclickError::IpcServerFailed("socket path has no parent directory".to_string())
        })?;

        fs::create_dir_all(parent).map_err(|e| {
            RuclickError::IpcServerFailed(format!(
                "failed to create runtime dir '{}': {e}",
                parent.display()
            ))
        })?;
        fs::set_permissions(parent, Permissions::from_mode(0o700)).map_err(|e| {
            RuclickError::IpcServerFailed(format!(
                "failed to set 0700 permissions on '{}': {e}",
                parent.display()
            ))
        })?;

        prepare_socket_path(&socket_path)?;

        let listener = UnixListener::bind(&socket_path).map_err(|e| {
            RuclickError::IpcServerFailed(format!(
                "failed to bind control socket '{}': {e}",
                socket_path.display()
            ))
        })?;
        fs::set_permissions(&socket_path, Permissions::from_mode(0o600)).map_err(|e| {
            let _ = fs::remove_file(&socket_path);
            RuclickError::IpcServerFailed(format!(
                "failed to set 0600 permissions on '{}': {e}",
                socket_path.display()
            ))
        })?;

        let sock_meta = fs::symlink_metadata(&socket_path).map_err(|e| {
            let _ = fs::remove_file(&socket_path);
            RuclickError::IpcServerFailed(format!(
                "failed to inspect bound socket '{}': {e}",
                socket_path.display()
            ))
        })?;
        let socket_identity = (sock_meta.dev(), sock_meta.ino());

        let stop_flag = Arc::new(AtomicBool::new(false));
        let thread_stop = stop_flag.clone();
        let join_handle = thread::Builder::new()
            .name("ruclick-ipc".to_string())
            .spawn(move || run_listener_loop(listener, cmd_tx, thread_stop))
            .map_err(|e| {
                let _ = fs::remove_file(&socket_path);
                RuclickError::IpcServerFailed(format!("failed to spawn listener thread: {e}"))
            })?;

        Ok(Self {
            socket_path,
            socket_identity,
            stop_flag,
            join_handle: Some(join_handle),
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Stops accepting new connections, joins the listener thread, and removes the socket
    /// only if it still matches this instance's `(dev, ino)` identity.
    pub fn shutdown(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        // Wake the blocking `accept()` call.
        let _ = UnixStream::connect(&self.socket_path);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
        if let Ok(meta) = fs::symlink_metadata(&self.socket_path)
            && meta.file_type().is_socket()
            && (meta.dev(), meta.ino()) == self.socket_identity
        {
            let _ = fs::remove_file(&self.socket_path);
        }
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        if self.join_handle.is_some() {
            self.shutdown();
        }
    }
}

fn prepare_socket_path(socket_path: &Path) -> Result<(), RuclickError> {
    match fs::symlink_metadata(socket_path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(RuclickError::IpcServerFailed(format!(
            "failed to inspect existing path '{}': {e}",
            socket_path.display()
        ))),
        Ok(meta) => {
            if !meta.file_type().is_socket() {
                return Err(RuclickError::IpcServerFailed(format!(
                    "refusing to overwrite non-socket file '{}'",
                    socket_path.display()
                )));
            }
            match UnixStream::connect(socket_path) {
                Ok(_) => Err(RuclickError::IpcServerFailed(format!(
                    "another ruclick instance is already listening on '{}'",
                    socket_path.display()
                ))),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                    ) =>
                {
                    fs::remove_file(socket_path).map_err(|rem_err| {
                        RuclickError::IpcServerFailed(format!(
                            "failed to remove stale socket '{}': {rem_err}",
                            socket_path.display()
                        ))
                    })
                }
                Err(e) => Err(RuclickError::IpcServerFailed(format!(
                    "failed to probe existing socket '{}': {e}",
                    socket_path.display()
                ))),
            }
        }
    }
}

const MAX_CLIENTS: usize = 32;

fn run_listener_loop(
    listener: UnixListener,
    cmd_tx: Sender<RuntimeCommand>,
    stop_flag: Arc<AtomicBool>,
) {
    let active_clients = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut clients: Vec<JoinHandle<()>> = Vec::new();

    for stream_res in listener.incoming() {
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = stream_res else {
            continue;
        };
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }

        let mut index = 0;
        while index < clients.len() {
            if clients[index].is_finished() {
                let handle = clients.swap_remove(index);
                let _ = handle.join();
            } else {
                index += 1;
            }
        }

        let mut active = active_clients.load(Ordering::Relaxed);
        loop {
            if active >= MAX_CLIENTS {
                let mut stream = stream;
                let _ = writeln!(stream, "ERR reason=server_busy");
                break;
            }
            match active_clients.compare_exchange_weak(
                active,
                active + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    let client_commands = cmd_tx.clone();
                    let client_stop = stop_flag.clone();
                    let client_count = active_clients.clone();
                    match thread::Builder::new()
                        .name("ruclick-ipc-client".to_string())
                        .spawn(move || {
                            handle_client(stream, &client_commands, &client_stop);
                            client_count.fetch_sub(1, Ordering::AcqRel);
                        })
                    {
                        Ok(handle) => clients.push(handle),
                        Err(_) => {
                            active_clients.fetch_sub(1, Ordering::AcqRel);
                        }
                    }
                    break;
                }
                Err(current) => active = current,
            }
        }
    }

    // Client workers use a bounded read timeout so they observe shutdown promptly.
    for handle in clients {
        let _ = handle.join();
    }
}

fn handle_client(
    stream: UnixStream,
    cmd_tx: &Sender<RuntimeCommand>,
    stop_flag: &AtomicBool,
) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);

    while !stop_flag.load(Ordering::SeqCst) {
        let raw = match read_request_line(&mut reader, stop_flag) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(err) => {
                if err.kind() == io::ErrorKind::InvalidData {
                    let _ = writeln!(writer, "ERR reason=request_too_large");
                }
                break;
            }
        };

        let Some(command) = ControlCommand::from_wire(&raw) else {
            if writeln!(writer, "ERR reason=unknown_command").is_err() {
                break;
            }
            continue;
        };

        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if cmd_tx
            .send(RuntimeCommand::Control {
                command,
                reply: reply_tx,
            })
            .is_err()
        {
            let _ = writeln!(writer, "ERR reason=runtime_not_available");
            break;
        }

        let response = match reply_rx.recv_timeout(IO_TIMEOUT) {
            Ok(resp) => resp.to_wire_line(),
            Err(_) => "ERR reason=runtime_not_available".to_string(),
        };
        if writeln!(writer, "{response}").is_err() || writer.flush().is_err() {
            break;
        }
    }
}

/// Reads one bounded newline-terminated request. Timeouts are retried so an idle
/// persistent client does not occupy the listener and still observes server shutdown.
fn read_request_line(
    reader: &mut impl Read,
    stop_flag: &AtomicBool,
) -> io::Result<Option<String>> {
    let mut raw = Vec::with_capacity(16);
    loop {
        if stop_flag.load(Ordering::SeqCst) {
            return Ok(None);
        }

        let mut byte = [0u8; 1];
        match reader.read(&mut byte) {
            Ok(0) if raw.is_empty() => return Ok(None),
            Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "incomplete request")),
            Ok(_) if byte[0] == b'\n' => {
                return String::from_utf8(raw)
                    .map(Some)
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "request is not UTF-8"));
            }
            Ok(_) => {
                if raw.len() >= MAX_REQUEST_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "request exceeds maximum size",
                    ));
                }
                raw.push(byte[0]);
            }
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::Interrupted
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(err) => return Err(err),
        }
    }
}

/// Sends a control command to the running `ruclick` standby server at `$XDG_RUNTIME_DIR/ruclick/control.sock`.
pub fn send_control_command(command: ControlCommand) -> Result<ControlResponse, RuclickError> {
    let socket_path = resolve_socket_path()?;
    send_control_command_at(&socket_path, command)
}

/// Sends a control command to a Unix socket at `socket_path`.
pub fn send_control_command_at(
    socket_path: &Path,
    command: ControlCommand,
) -> Result<ControlResponse, RuclickError> {
    let mut stream = UnixStream::connect(socket_path).map_err(|e| {
        RuclickError::IpcClientFailed(format!(
            "cannot connect to ruclick control socket '{}': {e}; ensure `ruclick start --standby` is running",
            socket_path.display()
        ))
    })?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    writeln!(stream, "{}", command.as_wire()).map_err(|e| {
        RuclickError::IpcClientFailed(format!("failed to send control command: {e}"))
    })?;
    stream.flush().map_err(|e| {
        RuclickError::IpcClientFailed(format!("failed to flush control command: {e}"))
    })?;

    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).map_err(|e| {
        RuclickError::IpcClientFailed(format!("failed to read control response: {e}"))
    })?;

    parse_wire_response(&line)
}

fn parse_wire_response(line: &str) -> Result<ControlResponse, RuclickError> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("OK ") {
        let mut state = None;
        let mut button = None;
        let mut interval_ns = None;
        let mut interval_us = None;
        let mut count = None;
        let mut clicks = 0u64;

        for token in rest.split_whitespace() {
            if let Some((k, v)) = token.split_once('=') {
                match k {
                    "state" => {
                        state = match v {
                            "standby" => Some(RuntimeState::Standby),
                            "running" => Some(RuntimeState::Running),
                            "shutting_down" => Some(RuntimeState::ShuttingDown),
                            _ => None,
                        };
                    }
                    "button" => {
                        button = match v {
                            "left" => Some(MouseButton::Left),
                            "right" => Some(MouseButton::Right),
                            "middle" => Some(MouseButton::Middle),
                            _ => None,
                        };
                    }
                    "interval_ns" => {
                        interval_ns = v.parse::<u128>().ok().and_then(|ns| {
                            let secs = u64::try_from(ns / 1_000_000_000).ok()?;
                            let subsec = (ns % 1_000_000_000) as u32;
                            Some(Duration::new(secs, subsec))
                        });
                    }
                    "interval_us" => {
                        interval_us = v.parse::<u64>().ok().map(Duration::from_micros);
                    }
                    "count" => {
                        count = if v == "unlimited" {
                            Some(None)
                        } else {
                            v.parse::<u64>().ok().and_then(NonZeroU64::new).map(Some)
                        };
                    }
                    "clicks" => {
                        clicks = v.parse::<u64>().unwrap_or(0);
                    }
                    _ => {}
                }
            }
        }

        let interval = interval_ns.or(interval_us);
        if let (Some(state), Some(button), Some(interval), Some(count)) =
            (state, button, interval, count)
        {
            return Ok(ControlResponse::Ok(RuntimeStatus {
                state,
                button,
                interval,
                count,
                clicks,
            }));
        }
        return Err(RuclickError::IpcClientFailed(format!(
            "malformed OK response from server: '{trimmed}'"
        )));
    }

    if let Some(rest) = trimmed.strip_prefix("ERR ") {
        let reason = rest
            .strip_prefix("reason=")
            .unwrap_or(rest)
            .trim()
            .to_string();
        return Ok(ControlResponse::Err { reason });
    }

    Err(RuclickError::IpcClientFailed(format!(
        "unexpected response from server: '{trimmed}'"
    )))
}
