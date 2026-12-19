use std::fmt;
use std::path::{Path, PathBuf};

use secrecy::SecretString;
use thiserror::Error;
use tracing_subscriber::EnvFilter;
use url::Url;

use crate::cli::{Cli, Command};

pub const DEFAULT_LOG_FILTER: &str = "trip_mcp=info,warn";
pub const DEFAULT_HTTP_BIND: &str = "127.0.0.1:3001";
pub const DEFAULT_HTTP_PATH: &str = "/mcp";

/// Resolved authentication method for talking to TRIP.
#[derive(Clone)]
pub enum Auth {
    ApiToken(SecretString),
    Login {
        username: String,
        password: SecretString,
    },
}

impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Auth::ApiToken(_) => f.write_str("ApiToken(<redacted>)"),
            Auth::Login { username, .. } => f
                .debug_struct("Login")
                .field("username", username)
                .field("password", &"<redacted>")
                .finish(),
        }
    }
}

impl Auth {
    /// Short, non-secret description safe for logs.
    pub fn kind(&self) -> &'static str {
        match self {
            Auth::ApiToken(_) => "api_token",
            Auth::Login { .. } => "login",
        }
    }

    pub fn api_token(&self) -> Option<&SecretString> {
        match self {
            Auth::ApiToken(token) => Some(token),
            Auth::Login { .. } => None,
        }
    }

    pub fn login(&self) -> Option<(&str, &SecretString)> {
        match self {
            Auth::Login { username, password } => Some((username.as_str(), password)),
            Auth::ApiToken(_) => None,
        }
    }
}

#[derive(Clone)]
pub struct HttpSettings {
    pub bind: String,
    pub path: String,
    pub mcp_token: Option<SecretString>,
    pub allow_unauthenticated_http: bool,
}

impl fmt::Debug for HttpSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpSettings")
            .field("bind", &self.bind)
            .field("path", &self.path)
            .field("mcp_token", &self.mcp_token.as_ref().map(|_| "<redacted>"))
            .field(
                "allow_unauthenticated_http",
                &self.allow_unauthenticated_http,
            )
            .finish()
    }
}

#[derive(Debug, Clone)]
pub enum Mode {
    Stdio,
    Http(HttpSettings),
}

impl Mode {
    pub fn transport_name(&self) -> &'static str {
        match self {
            Mode::Stdio => "stdio",
            Mode::Http(_) => "http",
        }
    }
}

/// Fully resolved configuration with CLI > environment > default precedence.
#[derive(Debug, Clone)]
pub struct Config {
    pub mode: Mode,
    pub api_url: String,
    pub auth: Auth,
    pub read_only: bool,
    pub log_filter: String,
    /// Non-secret warnings to log after tracing is initialized.
    pub warnings: Vec<String>,
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("TRIP API URL is required: pass --api-url or set TRIP_API_URL")]
    MissingApiUrl,

    #[error(
        "invalid TRIP API URL: expected an absolute http(s) URL with a host and no query, fragment, or embedded credentials"
    )]
    InvalidApiUrl,

    #[error(
        "no TRIP authentication configured: pass --api-token/--api-token-file or set TRIP_API_TOKEN, or pass --username and --password/--password-file or set TRIP_USERNAME and TRIP_PASSWORD"
    )]
    MissingAuth,

    #[error(
        "TRIP login requires both username and password (configure {missing} via CLI or environment)"
    )]
    IncompleteLogin { missing: &'static str },

    #[error("conflicting options: {first} and {second} cannot both be set")]
    ConflictingArgs {
        first: &'static str,
        second: &'static str,
    },

    #[error("failed to read {kind} file {path}: {source}")]
    ReadFile {
        kind: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("invalid boolean value for {var}: expected true/false, 1/0, yes/no, or on/off")]
    InvalidBoolEnv { var: &'static str },

    #[error("invalid HTTP path: {reason}")]
    InvalidHttpPath { reason: &'static str },

    #[error("TRIP_MCP_BIND must not be empty")]
    EmptyBind,

    #[error("--mcp-token must not be empty when provided")]
    EmptyMcpToken,

    #[error("invalid log filter {filter:?}: {reason}")]
    InvalidLogFilter { filter: String, reason: String },
}

impl Config {
    /// Resolve configuration from parsed CLI arguments and the process environment.
    pub fn resolve(cli: Cli) -> Result<Self, ConfigError> {
        Self::resolve_with_env(cli, |key| std::env::var(key).ok())
    }

    /// Testable resolver with an injected environment lookup.
    pub fn resolve_with_env<F>(cli: Cli, env: F) -> Result<Self, ConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let env_value = |key: &str| env(key).filter(|value| !value.is_empty());

        let common = match &cli.command {
            Command::Stdio(args) => &args.common,
            Command::Http(args) => &args.common,
        };

        // --- API URL ---
        let raw_api_url = common
            .api_url
            .clone()
            .or_else(|| env_value("TRIP_API_URL"))
            .ok_or(ConfigError::MissingApiUrl)?;
        let api_url = validate_api_url(raw_api_url.trim())?;

        // --- API token (CLI token / CLI token file / env token) ---
        if common.api_token.is_some() && common.api_token_file.is_some() {
            return Err(ConfigError::ConflictingArgs {
                first: "--api-token",
                second: "--api-token-file",
            });
        }
        let token = if let Some(token) = common.api_token.clone() {
            if token.is_empty() {
                return Err(ConfigError::MissingAuth);
            }
            Some(SecretString::from(token))
        } else if let Some(path) = common.api_token_file.as_deref() {
            Some(SecretString::from(read_secret_file(path, "API token")?))
        } else {
            env_value("TRIP_API_TOKEN").map(SecretString::from)
        };

        // --- Login credentials ---
        if common.password.is_some() && common.password_file.is_some() {
            return Err(ConfigError::ConflictingArgs {
                first: "--password",
                second: "--password-file",
            });
        }
        let username = common
            .username
            .clone()
            .or_else(|| env_value("TRIP_USERNAME"));
        let password = if let Some(password) = common.password.clone() {
            Some(SecretString::from(password))
        } else if let Some(path) = common.password_file.as_deref() {
            Some(SecretString::from(read_secret_file(path, "password")?))
        } else {
            env_value("TRIP_PASSWORD").map(SecretString::from)
        };

        let mut warnings = Vec::new();
        if token.is_some() && (username.is_some() || password.is_some()) {
            warnings.push(
                "both API token and login credentials are configured; using API token".to_string(),
            );
        }

        let auth = if let Some(token) = token {
            Auth::ApiToken(token)
        } else {
            match (username, password) {
                (Some(username), Some(password)) => Auth::Login { username, password },
                (None, None) => return Err(ConfigError::MissingAuth),
                (None, Some(_)) => {
                    return Err(ConfigError::IncompleteLogin {
                        missing: "username",
                    })
                }
                (Some(_), None) => {
                    return Err(ConfigError::IncompleteLogin {
                        missing: "password",
                    })
                }
            }
        };

        // --- Safe mode: CLI flag > TRIP_MCP_READ_ONLY > false ---
        let read_only = if common.read_only {
            true
        } else if let Some(value) = env_value("TRIP_MCP_READ_ONLY") {
            parse_bool_env("TRIP_MCP_READ_ONLY", &value)?
        } else {
            false
        };

        // --- Log filter: CLI > RUST_LOG > default ---
        let log_filter = common
            .log_level
            .clone()
            .or_else(|| env_value("RUST_LOG"))
            .unwrap_or_else(|| DEFAULT_LOG_FILTER.to_string());
        let log_filter = log_filter.trim().to_string();
        if log_filter.is_empty() {
            return Err(ConfigError::InvalidLogFilter {
                filter: log_filter,
                reason: "filter must not be empty".to_string(),
            });
        }
        if let Err(err) = EnvFilter::try_new(&log_filter) {
            return Err(ConfigError::InvalidLogFilter {
                filter: log_filter,
                reason: err.to_string(),
            });
        }

        // --- Transport settings ---
        let mode = match cli.command {
            Command::Stdio(_) => Mode::Stdio,
            Command::Http(http) => {
                let bind = http
                    .bind
                    .clone()
                    .or_else(|| env_value("TRIP_MCP_BIND"))
                    .unwrap_or_else(|| DEFAULT_HTTP_BIND.to_string());
                let bind = bind.trim().to_string();
                if bind.is_empty() {
                    return Err(ConfigError::EmptyBind);
                }

                let path = http
                    .http_path
                    .clone()
                    .or_else(|| env_value("TRIP_MCP_HTTP_PATH"))
                    .unwrap_or_else(|| DEFAULT_HTTP_PATH.to_string());
                validate_http_path(&path)?;

                let mcp_token = if let Some(token) = http.mcp_token.clone() {
                    if token.is_empty() {
                        return Err(ConfigError::EmptyMcpToken);
                    }
                    Some(SecretString::from(token))
                } else {
                    env_value("TRIP_MCP_TOKEN").map(SecretString::from)
                };

                let allow_unauthenticated_http = if http.allow_unauthenticated_http {
                    true
                } else if let Some(value) = env_value("TRIP_MCP_ALLOW_UNAUTHENTICATED_HTTP") {
                    parse_bool_env("TRIP_MCP_ALLOW_UNAUTHENTICATED_HTTP", &value)?
                } else {
                    false
                };

                Mode::Http(HttpSettings {
                    bind,
                    path,
                    mcp_token,
                    allow_unauthenticated_http,
                })
            }
        };

        Ok(Config {
            mode,
            api_url,
            auth,
            read_only,
            log_filter,
            warnings,
        })
    }
}

fn validate_api_url(raw: &str) -> Result<String, ConfigError> {
    let parsed = Url::parse(raw).map_err(|_| ConfigError::InvalidApiUrl)?;
    let scheme_ok = matches!(parsed.scheme(), "http" | "https");
    if !scheme_ok
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(ConfigError::InvalidApiUrl);
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

fn validate_http_path(path: &str) -> Result<(), ConfigError> {
    if !path.starts_with('/') {
        return Err(ConfigError::InvalidHttpPath {
            reason: "must start with '/'",
        });
    }
    if path.contains('?') || path.contains('#') {
        return Err(ConfigError::InvalidHttpPath {
            reason: "must not contain a query string or fragment",
        });
    }
    if path.chars().any(char::is_whitespace) {
        return Err(ConfigError::InvalidHttpPath {
            reason: "must not contain whitespace",
        });
    }
    Ok(())
}

fn parse_bool_env(var: &'static str, value: &str) -> Result<bool, ConfigError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(ConfigError::InvalidBoolEnv { var }),
    }
}

fn read_secret_file(path: &Path, kind: &'static str) -> Result<String, ConfigError> {
    let content = std::fs::read_to_string(path).map_err(|source| ConfigError::ReadFile {
        kind,
        path: path.to_path_buf(),
        source,
    })?;
    Ok(content.trim_end_matches(['\n', '\r']).to_string())
}

#[cfg(test)]
mod tests {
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
        assert!(cfg.warnings.is_empty());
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
            _ => panic!("expected http mode"),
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
            _ => panic!("expected http mode"),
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
}
