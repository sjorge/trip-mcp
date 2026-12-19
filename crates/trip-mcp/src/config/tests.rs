//! Unit tests for `config`.

use super::*;
use clap::Parser;
use secrecy::ExposeSecret;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

fn env_map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

fn resolve(args: &[&str], env: &HashMap<String, String>) -> Result<Config, ConfigError> {
    let mut full = vec!["trip-mcp"];
    full.extend_from_slice(args);
    let cli = Cli::try_parse_from(full).expect("CLI should parse");
    Config::resolve_with_env(cli, |key| env.get(key).cloned())
}

fn base_env() -> HashMap<String, String> {
    env_map(&[
        ("TRIP_API_URL", "http://env.example:8080"),
        ("TRIP_API_TOKEN", "env-token-secret"),
    ])
}

fn write_temp_secret(name: &str, content: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "trip-mcp-test-{}-{}-{}",
        std::process::id(),
        name,
        n
    ));
    std::fs::write(&path, content).unwrap();
    path
}

#[test]
fn cli_values_override_environment() {
    let env = env_map(&[
        ("TRIP_API_URL", "http://env.example:8080/base"),
        ("TRIP_API_TOKEN", "env-token"),
        ("TRIP_USERNAME", "env-user"),
        ("TRIP_PASSWORD", "env-pass"),
        ("TRIP_MCP_READ_ONLY", "false"),
        ("RUST_LOG", "warn"),
    ]);
    let cfg = resolve(
        &[
            "stdio",
            "--api-url",
            "http://cli.example:9000/sub/",
            "--api-token",
            "cli-token",
            "--read-only",
            "--log-level",
            "debug",
        ],
        &env,
    )
    .unwrap();
    assert_eq!(cfg.api_url, "http://cli.example:9000/sub");
    assert_eq!(cfg.auth.kind(), "api_token");
    assert_eq!(cfg.auth.api_token().unwrap().expose_secret(), "cli-token");
    assert!(cfg.read_only);
    assert_eq!(cfg.log_filter, "debug");
    assert_eq!(cfg.warnings.len(), 1);
    assert!(!cfg.warnings[0].contains("cli-token"));
    assert!(!cfg.warnings[0].contains("env-pass"));
}

#[test]
fn environment_values_used_when_cli_absent() {
    let env = env_map(&[
        ("TRIP_API_URL", "https://trip.example/subpath/"),
        ("TRIP_API_TOKEN", "env-token"),
        ("TRIP_MCP_READ_ONLY", "yes"),
        ("RUST_LOG", "trip_mcp=debug,warn"),
    ]);
    let cfg = resolve(&["stdio"], &env).unwrap();
    assert_eq!(cfg.api_url, "https://trip.example/subpath");
    assert_eq!(cfg.auth.kind(), "api_token");
    assert_eq!(cfg.auth.api_token().unwrap().expose_secret(), "env-token");
    assert!(cfg.read_only);
    assert_eq!(cfg.log_filter, "trip_mcp=debug,warn");
    assert_eq!(cfg.mode.transport_name(), "stdio");
    assert_eq!(cfg.warnings, Vec::<String>::new());
}

#[test]
fn login_credentials_work_without_token() {
    let env = env_map(&[
        ("TRIP_API_URL", "http://trip.example"),
        ("TRIP_USERNAME", "env-user"),
        ("TRIP_PASSWORD", "env-pass"),
    ]);
    let cfg = resolve(&["stdio"], &env).unwrap();
    assert_eq!(cfg.auth.kind(), "login");
    let (user, pass) = cfg.auth.login().unwrap();
    assert_eq!(user, "env-user");
    assert_eq!(pass.expose_secret(), "env-pass");
}

#[test]
fn cli_login_credentials_override_env() {
    let env = env_map(&[
        ("TRIP_API_URL", "http://trip.example"),
        ("TRIP_USERNAME", "env-user"),
        ("TRIP_PASSWORD", "env-pass"),
    ]);
    let cfg = resolve(
        &["stdio", "--username", "cli-user", "--password", "cli-pass"],
        &env,
    )
    .unwrap();
    let (user, pass) = cfg.auth.login().unwrap();
    assert_eq!(user, "cli-user");
    assert_eq!(pass.expose_secret(), "cli-pass");
}

#[test]
fn token_wins_over_login_credentials_with_redacted_warning() {
    let env = env_map(&[
        ("TRIP_API_URL", "http://trip.example"),
        ("TRIP_API_TOKEN", "super-secret-token"),
        ("TRIP_USERNAME", "owner"),
        ("TRIP_PASSWORD", "super-secret-password"),
    ]);
    let cfg = resolve(&["stdio"], &env).unwrap();
    assert_eq!(cfg.auth.kind(), "api_token");
    assert_eq!(
        cfg.auth.api_token().unwrap().expose_secret(),
        "super-secret-token"
    );
    assert_eq!(cfg.warnings.len(), 1);
    assert!(cfg.warnings[0].contains("using API token"));
    assert!(!cfg.warnings[0].contains("super-secret-token"));
    assert!(!cfg.warnings[0].contains("super-secret-password"));
}

#[test]
fn token_file_and_password_file_are_read_with_trailing_newline_stripped() {
    let token_path = write_temp_secret("token", "file-token-value\n");
    let pass_path = write_temp_secret("pass", "file-pass-value\r\n");
    let env = env_map(&[("TRIP_API_URL", "http://trip.example")]);
    let cfg = resolve(
        &["stdio", "--api-token-file", token_path.to_str().unwrap()],
        &env,
    )
    .unwrap();
    assert_eq!(
        cfg.auth.api_token().unwrap().expose_secret(),
        "file-token-value"
    );
    let cfg_login = resolve(
        &[
            "stdio",
            "--username",
            "owner",
            "--password-file",
            pass_path.to_str().unwrap(),
        ],
        &env,
    )
    .unwrap();
    assert_eq!(
        cfg_login.auth.login().unwrap().1.expose_secret(),
        "file-pass-value"
    );
    let _ = std::fs::remove_file(token_path);
    let _ = std::fs::remove_file(pass_path);
}

#[test]
fn missing_api_url_is_actionable_error() {
    let err = resolve(&["stdio", "--api-token", "t"], &HashMap::new()).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("--api-url"));
    assert!(msg.contains("TRIP_API_URL"));
}

#[test]
fn missing_auth_is_actionable_error() {
    let env = env_map(&[("TRIP_API_URL", "http://trip.example")]);
    let err = resolve(&["stdio"], &env).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("--api-token"));
    assert!(msg.contains("TRIP_API_TOKEN"));
    assert!(msg.contains("--username"));
}

#[test]
fn incomplete_login_is_rejected() {
    let env = env_map(&[
        ("TRIP_API_URL", "http://trip.example"),
        ("TRIP_USERNAME", "owner"),
    ]);
    let err = resolve(&["stdio"], &env).unwrap_err();
    assert!(matches!(
        err,
        ConfigError::IncompleteLogin {
            missing: "password"
        }
    ));
    assert!(err.to_string().contains("password"));
}

#[test]
fn invalid_api_urls_are_rejected_without_echoing_them() {
    for bad in [
        "not-a-url",
        "ftp://trip.example",
        "http://trip.example/path?x=1",
        "http://trip.example/#frag",
        "http://user:password@trip.example",
    ] {
        let env = env_map(&[("TRIP_API_URL", bad), ("TRIP_API_TOKEN", "tok")]);
        let err = resolve(&["stdio"], &env).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidApiUrl), "bad={bad}");
        assert!(!err.to_string().contains("password"));
    }
}

#[test]
fn conflicting_secret_flags_are_rejected() {
    let env = base_env();
    let err = resolve(
        &["stdio", "--api-token", "one", "--api-token-file", "/tmp/x"],
        &env,
    )
    .unwrap_err();
    assert!(matches!(err, ConfigError::ConflictingArgs { .. }));
    let err = resolve(
        &["stdio", "--password", "one", "--password-file", "/tmp/x"],
        &env,
    )
    .unwrap_err();
    assert!(matches!(err, ConfigError::ConflictingArgs { .. }));
    assert!(!err.to_string().contains("one"));
}

#[test]
fn invalid_read_only_env_is_rejected() {
    let env = env_map(&[
        ("TRIP_API_URL", "http://trip.example"),
        ("TRIP_API_TOKEN", "tok"),
        ("TRIP_MCP_READ_ONLY", "maybe"),
    ]);
    let err = resolve(&["stdio"], &env).unwrap_err();
    assert!(matches!(
        err,
        ConfigError::InvalidBoolEnv {
            var: "TRIP_MCP_READ_ONLY"
        }
    ));
}

#[test]
fn secrets_are_redacted_in_debug_output() {
    let token_path = write_temp_secret("debug-token", "debug-token-secret\n");
    let env = env_map(&[
        ("TRIP_API_URL", "http://trip.example"),
        ("TRIP_PASSWORD", "debug-password-secret"),
        ("TRIP_MCP_TOKEN", "debug-mcp-secret"),
    ]);
    let cfg = resolve(
        &[
            "http",
            "--api-token-file",
            token_path.to_str().unwrap(),
            "--username",
            "owner",
        ],
        &env,
    )
    .unwrap();
    let debug = format!("{cfg:?}");
    assert!(!debug.contains("debug-token-secret"), "{debug}");
    assert!(!debug.contains("debug-password-secret"), "{debug}");
    assert!(!debug.contains("debug-mcp-secret"), "{debug}");
    assert!(debug.contains("<redacted>"));
    let _ = std::fs::remove_file(token_path);
}

#[test]
fn http_defaults_and_cli_env_precedence() {
    let env = env_map(&[
        ("TRIP_API_URL", "http://trip.example"),
        ("TRIP_API_TOKEN", "tok"),
    ]);
    let cfg = resolve(&["http"], &env).unwrap();
    match cfg.mode {
        Mode::Http(http) => {
            assert_eq!(http.bind, "127.0.0.1:3001");
            assert_eq!(http.path, "/mcp");
            assert!(http.mcp_token.is_none());
            assert!(!http.allow_unauthenticated_http);
        }
        Mode::Stdio => panic!("expected http mode"),
    }

    let env = env_map(&[
        ("TRIP_API_URL", "http://trip.example"),
        ("TRIP_API_TOKEN", "tok"),
        ("TRIP_MCP_BIND", "0.0.0.0:9000"),
        ("TRIP_MCP_HTTP_PATH", "/custom-env"),
        ("TRIP_MCP_TOKEN", "env-mcp-token"),
    ]);
    let cfg = resolve(
        &[
            "http",
            "--bind",
            "127.0.0.1:4000",
            "--http-path",
            "/custom-cli",
            "--mcp-token",
            "cli-mcp-token",
        ],
        &env,
    )
    .unwrap();
    match cfg.mode {
        Mode::Http(http) => {
            assert_eq!(http.bind, "127.0.0.1:4000");
            assert_eq!(http.path, "/custom-cli");
            assert_eq!(http.mcp_token.unwrap().expose_secret(), "cli-mcp-token");
        }
        Mode::Stdio => panic!("expected http mode"),
    }
}

#[test]
fn invalid_http_path_and_log_filter_rejected() {
    let env = base_env();
    let err = resolve(&["http", "--http-path", "mcp"], &env).unwrap_err();
    assert!(matches!(err, ConfigError::InvalidHttpPath { .. }));
    let err = resolve(&["http", "--http-path", "/mcp?x=1"], &env).unwrap_err();
    assert!(matches!(err, ConfigError::InvalidHttpPath { .. }));
    let err = resolve(&["stdio", "--log-level", "["], &env).unwrap_err();
    assert!(matches!(err, ConfigError::InvalidLogFilter { .. }));
}

#[test]
fn token_file_error_does_not_leak_secret_and_mentions_path() {
    let env = env_map(&[("TRIP_API_URL", "http://trip.example")]);
    let err = resolve(
        &[
            "stdio",
            "--api-token-file",
            "/definitely/missing/token-file",
        ],
        &env,
    )
    .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("/definitely/missing/token-file"));
    assert!(msg.contains("API token"));
}
