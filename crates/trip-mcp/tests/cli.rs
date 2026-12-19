use std::process::{Command, Output};

fn bin() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_trip-mcp"));
    cmd.env_clear();
    cmd
}

fn run(args: &[&str]) -> Output {
    bin().args(args).output().expect("run trip-mcp")
}

#[test]
fn help_lists_subcommands_and_options() {
    let out = run(&["--help"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.is_empty(), "help should not write stderr: {stderr}");
    assert!(stdout.contains("stdio"));
    assert!(stdout.contains("http"));
    assert!(stdout.contains("Usage:"));
}

#[test]
fn stdio_help_shows_all_common_options() {
    let out = run(&["stdio", "--help"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    for flag in [
        "--api-url",
        "--api-token",
        "--api-token-file",
        "--username",
        "--password",
        "--password-file",
        "--read-only",
        "--log-level",
    ] {
        assert!(stdout.contains(flag), "missing {flag} in help:\n{stdout}");
    }
}

#[test]
fn missing_config_exits_nonzero_with_actionable_stderr() {
    let out = run(&["stdio"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("TRIP API URL is required"), "{stderr}");
    assert!(stderr.contains("--api-url"), "{stderr}");
}

#[test]
fn missing_auth_exits_nonzero_with_actionable_stderr() {
    let out = run(&["stdio", "--api-url", "http://127.0.0.1:8080"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("no TRIP authentication configured"),
        "{stderr}"
    );
    assert!(stderr.contains("TRIP_API_TOKEN"), "{stderr}");
    assert!(stderr.contains("--username"), "{stderr}");
}

#[test]
fn valid_config_logs_only_to_stderr_and_redacts_secret() {
    let out = bin()
        .args([
            "stdio",
            "--api-url",
            "http://127.0.0.1:8080",
            "--api-token",
            "integration-secret-token",
        ])
        .output()
        .expect("run trip-mcp");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stdout.is_empty(),
        "logs must not go to stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("configuration loaded"), "{stderr}");
    assert!(!stderr.contains("integration-secret-token"), "{stderr}");
}

#[test]
fn env_configuration_is_accepted_and_cli_wins() {
    let out = bin()
        .env("TRIP_API_URL", "http://env.invalid:1111")
        .env("TRIP_API_TOKEN", "env-secret-token")
        .args([
            "http",
            "--bind",
            "0.0.0.0:0",
            "--api-url",
            "http://cli.invalid:2222",
            "--api-token",
            "cli-secret-token",
        ])
        .output()
        .expect("run trip-mcp");
    // Non-loopback bind without an MCP token fails after config resolution/logging.
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("http://cli.invalid:2222"), "{stderr}");
    assert!(stderr.contains("non-loopback"), "{stderr}");
    assert!(!stderr.contains("env.invalid"), "{stderr}");
    assert!(!stderr.contains("cli-secret-token"), "{stderr}");
    assert!(!stderr.contains("env-secret-token"), "{stderr}");
}
