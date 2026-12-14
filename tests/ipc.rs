use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ruclick::config::{ClickConfig, MouseButton};
use ruclick::error::RuclickError;
use ruclick::input::InputBackend;
use ruclick::ipc::{ControlServer, send_control_command_at};
use ruclick::runtime::{ControlCommand, ControlResponse, RuntimeCommand, RuntimeState};
use ruclick::scheduler::{MpscClock, run_standby_session};

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "ruclick-ipc-test-{prefix}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn socket_path(&self) -> PathBuf {
        self.path.join("ruclick").join("control.sock")
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct NoopBackend;

impl InputBackend for NoopBackend {
    fn press(&mut self, _button: MouseButton) -> Result<(), RuclickError> {
        Ok(())
    }

    fn release(&mut self, _button: MouseButton) -> Result<(), RuclickError> {
        Ok(())
    }

    fn shutdown(&mut self) -> Result<(), RuclickError> {
        Ok(())
    }
}

fn sample_config() -> ClickConfig {
    ClickConfig {
        button: MouseButton::Left,
        interval: Duration::from_millis(100),
        count: None,
        delay: Duration::ZERO,
    }
}

fn send_raw(socket_path: &std::path::Path, payload: &[u8]) -> String {
    let mut stream = UnixStream::connect(socket_path).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    stream.write_all(payload).unwrap();
    stream.flush().unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    line
}

#[test]
fn socket_permissions_valid_commands_and_shutdown_cleanup() {
    let tmp = TempDirGuard::new("lifecycle");
    let sock_path = tmp.socket_path();

    let (tx, rx) = mpsc::channel();
    let mut server = ControlServer::bind_at(sock_path.clone(), tx.clone()).unwrap();

    let dir_mode = fs::metadata(sock_path.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    let sock_mode = fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700);
    assert_eq!(sock_mode, 0o600);

    let cfg = sample_config();
    let worker = thread::spawn(move || {
        let mut backend = NoopBackend;
        run_standby_session(&cfg, &mut backend, &MpscClock::new(rx)).unwrap();
    });

    assert!(matches!(
        send_control_command_at(&sock_path, ControlCommand::Status).unwrap(),
        ControlResponse::Ok(s) if s.state == RuntimeState::Standby && s.interval == Duration::from_millis(100)
    ));
    assert!(matches!(
        send_control_command_at(&sock_path, ControlCommand::Start).unwrap(),
        ControlResponse::Ok(s) if s.state == RuntimeState::Running
    ));
    assert!(matches!(
        send_control_command_at(&sock_path, ControlCommand::SpeedUp).unwrap(),
        ControlResponse::Ok(s) if s.state == RuntimeState::Running && s.interval == Duration::from_millis(80)
    ));
    assert!(matches!(
        send_control_command_at(&sock_path, ControlCommand::SpeedDown).unwrap(),
        ControlResponse::Ok(s) if s.state == RuntimeState::Running && s.interval == Duration::from_millis(100)
    ));
    assert!(matches!(
        send_control_command_at(&sock_path, ControlCommand::Stop).unwrap(),
        ControlResponse::Ok(s) if s.state == RuntimeState::Standby
    ));

    tx.send(RuntimeCommand::Shutdown).unwrap();
    worker.join().unwrap();
    server.shutdown();

    assert!(
        !sock_path.exists(),
        "control socket should be removed on shutdown"
    );
}

#[test]
fn invalid_command_oversized_request_and_disconnected_client() {
    let tmp = TempDirGuard::new("errors");
    let sock_path = tmp.socket_path();

    let (tx, rx) = mpsc::channel();
    let mut server = ControlServer::bind_at(sock_path.clone(), tx.clone()).unwrap();

    let cfg = sample_config();
    let worker = thread::spawn(move || {
        let mut backend = NoopBackend;
        run_standby_session(&cfg, &mut backend, &MpscClock::new(rx)).unwrap();
    });

    // Disconnected client without sending data should not break the listener.
    {
        let _stream = UnixStream::connect(&sock_path).unwrap();
    }

    // Invalid command
    let resp = send_raw(&sock_path, b"BOGUS\n");
    assert_eq!(resp.trim(), "ERR reason=unknown_command");

    // Oversized request (> 64 bytes)
    let big = vec![b'A'; 80];
    let resp_big = send_raw(&sock_path, &big);
    assert_eq!(resp_big.trim(), "ERR reason=request_too_large");

    // Server still responds normally afterwards.
    assert!(matches!(
        send_control_command_at(&sock_path, ControlCommand::Status).unwrap(),
        ControlResponse::Ok(s) if s.state == RuntimeState::Standby
    ));

    tx.send(RuntimeCommand::Shutdown).unwrap();
    worker.join().unwrap();
    server.shutdown();
}

#[test]
fn stale_socket_cleanup_existing_instance_and_non_socket_refusal() {
    let tmp = TempDirGuard::new("stale");
    let sock_path = tmp.socket_path();
    fs::create_dir_all(sock_path.parent().unwrap()).unwrap();

    // 1. Non-socket regular file must be refused.
    fs::write(&sock_path, b"not a socket").unwrap();
    let (tx1, _rx1) = mpsc::channel();
    let err_non_sock = ControlServer::bind_at(sock_path.clone(), tx1)
        .err()
        .expect("should refuse regular file");
    assert!(matches!(err_non_sock, RuclickError::IpcServerFailed(_)));
    fs::remove_file(&sock_path).unwrap();

    // 2. Stale socket (listener dropped without unlinking file) should be cleaned up and rebound.
    {
        let _dead_listener = UnixListener::bind(&sock_path).unwrap();
    }
    assert!(sock_path.exists());

    let (tx2, _rx2) = mpsc::channel();
    let mut server = ControlServer::bind_at(sock_path.clone(), tx2).unwrap();

    // 3. Active instance must reject a second ControlServer on the same socket.
    let (tx3, _rx3) = mpsc::channel();
    let err_active = ControlServer::bind_at(sock_path.clone(), tx3)
        .err()
        .expect("should reject second active instance");
    assert!(matches!(err_active, RuclickError::IpcServerFailed(_)));

    server.shutdown();
}

#[test]
fn concurrent_clients_succeed_without_dropping_requests() {
    let tmp = TempDirGuard::new("concurrent");
    let sock_path = tmp.socket_path();

    let (tx, rx) = mpsc::channel();
    let mut server = ControlServer::bind_at(sock_path.clone(), tx.clone()).unwrap();

    let cfg = sample_config();
    let worker = thread::spawn(move || {
        let mut backend = NoopBackend;
        run_standby_session(&cfg, &mut backend, &MpscClock::new(rx)).unwrap();
    });

    let mut handles = Vec::new();
    for _ in 0..8 {
        let p = sock_path.clone();
        handles.push(thread::spawn(move || {
            let resp = send_control_command_at(&p, ControlCommand::Status).unwrap();
            assert!(matches!(resp, ControlResponse::Ok(_)));
        }));
    }

    for h in handles {
        h.join().unwrap();
    }

    tx.send(RuntimeCommand::Shutdown).unwrap();
    worker.join().unwrap();
    server.shutdown();
}

#[test]
fn persistent_client_reuses_connection_without_blocking_other_clients() {
    let tmp = TempDirGuard::new("persistent");
    let sock_path = tmp.socket_path();

    let (tx, rx) = mpsc::channel();
    let mut server = ControlServer::bind_at(sock_path.clone(), tx.clone()).unwrap();

    let cfg = sample_config();
    let worker = thread::spawn(move || {
        let mut backend = NoopBackend;
        run_standby_session(&cfg, &mut backend, &MpscClock::new(rx)).unwrap();
    });

    // An idle persistent client must not serialize the accept loop.
    let idle_client = UnixStream::connect(&sock_path).unwrap();
    let start = std::time::Instant::now();
    assert!(matches!(
        send_control_command_at(&sock_path, ControlCommand::Status).unwrap(),
        ControlResponse::Ok(s) if s.state == RuntimeState::Standby
    ));
    assert!(
        start.elapsed() < Duration::from_millis(500),
        "an idle persistent client blocked another request"
    );

    // Multiple request/response lines must work on the same stream.
    let mut stream = UnixStream::connect(&sock_path).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());

    for (command, expected_state) in [
        (ControlCommand::Status, RuntimeState::Standby),
        (ControlCommand::Start, RuntimeState::Running),
        (ControlCommand::Stop, RuntimeState::Standby),
        (ControlCommand::Status, RuntimeState::Standby),
    ] {
        writeln!(stream, "{}", command.as_wire()).unwrap();
        stream.flush().unwrap();

        let mut response = String::new();
        reader.read_line(&mut response).unwrap();
        assert!(
            response.contains(&format!("state={}", expected_state.as_str())),
            "unexpected persistent response: {response}"
        );
    }

    drop(idle_client);
    drop(stream);
    tx.send(RuntimeCommand::Shutdown).unwrap();
    worker.join().unwrap();
    server.shutdown();
}

#[test]
fn client_fails_clearly_when_server_not_running() {
    let tmp = TempDirGuard::new("noserver");
    let err = send_control_command_at(&tmp.socket_path(), ControlCommand::Status).unwrap_err();
    assert!(matches!(err, RuclickError::IpcClientFailed(_)));
}

#[test]
fn interval_preserves_sub_microsecond_nanosecond_precision() {
    let tmp = TempDirGuard::new("nanos");
    let sock_path = tmp.socket_path();

    let (tx, rx) = mpsc::channel();
    let mut server = ControlServer::bind_at(sock_path.clone(), tx.clone()).unwrap();

    let cfg = ClickConfig {
        button: MouseButton::Left,
        interval: Duration::from_micros(15_001),
        count: None,
        delay: Duration::ZERO,
    };
    let worker = thread::spawn(move || {
        let mut backend = NoopBackend;
        run_standby_session(&cfg, &mut backend, &MpscClock::new(rx)).unwrap();
    });

    // 15_001_000ns * 4 / 5 = 12_000_800ns (12000.8us)
    let resp = send_control_command_at(&sock_path, ControlCommand::SpeedUp).unwrap();
    assert!(matches!(
        resp,
        ControlResponse::Ok(s) if s.interval == Duration::from_nanos(12_000_800)
    ));

    tx.send(RuntimeCommand::Shutdown).unwrap();
    worker.join().unwrap();
    server.shutdown();
}

#[test]
fn shutdown_does_not_unlink_socket_replaced_by_another_inode() {
    let tmp = TempDirGuard::new("inode");
    let sock_path = tmp.socket_path();

    let (tx, _rx) = mpsc::channel();
    let mut server = ControlServer::bind_at(sock_path.clone(), tx).unwrap();

    // Simulate another socket taking over the same path with a new inode.
    fs::remove_file(&sock_path).unwrap();
    let _replacement = UnixListener::bind(&sock_path).unwrap();

    server.shutdown();
    assert!(
        sock_path.exists(),
        "shutdown must not remove a socket belonging to a different inode"
    );
}
