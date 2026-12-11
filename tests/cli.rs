use std::process::Command;

fn ruclick_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ruclick"))
}

#[test]
fn help_and_version_succeed() {
    let help = ruclick_bin().arg("--help").output().expect("run --help");
    assert!(help.status.success());
    let stdout = String::from_utf8_lossy(&help.stdout);
    assert!(stdout.contains("ruclick"));
    assert!(stdout.contains("start"));

    let version = ruclick_bin()
        .arg("--version")
        .output()
        .expect("run --version");
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).contains("0.1.0"));
}

#[test]
fn invalid_cli_configs_return_exit_code_2() {
    for args in [
        vec!["start", "--count", "0"],
        vec!["start", "--interval", "5ms"],
        vec!["start", "--interval", "-10ms"],
        vec!["start", "--delay", "abc"],
        vec!["start", "--delay", "18446744073709551615s"],
        vec!["start", "--interval", "18446744073709551615s"],
        vec!["start", "--button", "invalid"],
    ] {
        let out = ruclick_bin().args(&args).output().expect("run ruclick");
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit code 2 for args {args:?}, got {:?}",
            out.status.code()
        );
    }
}
