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
    #[allow(clippy::too_many_lines)]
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
mod tests;
