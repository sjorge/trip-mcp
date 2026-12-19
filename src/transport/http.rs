use std::net::IpAddr;

use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use secrecy::{ExposeSecret, SecretString};
use thiserror::Error;
use tokio::net::TcpListener;

use crate::config::{Config, HttpSettings, Mode};
use crate::tools::registry::TripMcpServer;

#[derive(Debug, Error)]
pub enum HttpError {
    #[error(
        "refusing to bind non-loopback address {bind} without an MCP bearer token; set --mcp-token/TRIP_MCP_TOKEN or pass --allow-unauthenticated-http"
    )]
    NonLoopbackWithoutAuth { bind: String },

    #[error("invalid bind address {bind:?}: {reason}")]
    InvalidBind { bind: String, reason: &'static str },

    #[error("failed to bind HTTP server on {bind}: {source}")]
    Bind {
        bind: String,
        #[source]
        source: std::io::Error,
    },

    #[error("HTTP server error: {0}")]
    Server(#[source] std::io::Error),

    #[error("HTTP transport requested, but server was not configured for HTTP mode")]
    NotHttpMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BindParts {
    host: String,
    #[allow(dead_code)]
    port: u16,
}

fn parse_bind_host(bind: &str) -> Result<BindParts, HttpError> {
    let bind = bind.trim();
    if bind.is_empty() {
        return Err(HttpError::InvalidBind {
            bind: bind.to_string(),
            reason: "address must not be empty",
        });
    }
    let (host, port_text) = if let Some(rest) = bind.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return Err(HttpError::InvalidBind {
                bind: bind.to_string(),
                reason: "unterminated IPv6 address bracket",
            });
        };
        let host = &rest[..end];
        let after = &rest[end + 1..];
        let Some(port) = after.strip_prefix(':') else {
            return Err(HttpError::InvalidBind {
                bind: bind.to_string(),
                reason: "expected host:port",
            });
        };
        (host, port)
    } else {
        let Some((host, port)) = bind.rsplit_once(':') else {
            return Err(HttpError::InvalidBind {
                bind: bind.to_string(),
                reason: "expected host:port",
            });
        };
        if host.contains(':') {
            return Err(HttpError::InvalidBind {
                bind: bind.to_string(),
                reason: "IPv6 addresses must be bracketed, e.g. [::1]:3001",
            });
        }
        (host, port)
    };
    if host.is_empty() {
        return Err(HttpError::InvalidBind {
            bind: bind.to_string(),
            reason: "host must not be empty",
        });
    }
    if port_text.is_empty() {
        return Err(HttpError::InvalidBind {
            bind: bind.to_string(),
            reason: "port must not be empty",
        });
    }
    let port = port_text
        .parse::<u16>()
        .map_err(|_| HttpError::InvalidBind {
            bind: bind.to_string(),
            reason: "port must be a number between 0 and 65535",
        })?;
    Ok(BindParts {
        host: host.to_string(),
        port,
    })
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .map(|addr| addr.is_loopback())
            .unwrap_or(false)
}

/// Validate HTTP bind policy: non-loopback binds require either a bearer token
/// or the explicit `--allow-unauthenticated-http` acknowledgement.
pub fn validate_http_settings(http: &HttpSettings) -> Result<(), HttpError> {
    let parts = parse_bind_host(&http.bind)?;
    if !is_loopback_host(&parts.host)
        && http.mcp_token.is_none()
        && !http.allow_unauthenticated_http
    {
        return Err(HttpError::NonLoopbackWithoutAuth {
            bind: http.bind.clone(),
        });
    }
    Ok(())
}

pub async fn bind_listener(http: &HttpSettings) -> Result<TcpListener, HttpError> {
    validate_http_settings(http)?;
    TcpListener::bind(&http.bind)
        .await
        .map_err(|source| HttpError::Bind {
            bind: http.bind.clone(),
            source,
        })
}

#[derive(Clone)]
struct AuthState {
    token: Option<SecretString>,
}

fn parse_bearer(value: &str) -> Option<&str> {
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    let max_len = a.len().max(b.len());
    for index in 0..max_len {
        let left = a.get(index).copied().unwrap_or(0);
        let right = b.get(index).copied().unwrap_or(0);
        diff |= usize::from(left ^ right);
    }
    diff == 0
}

async fn require_bearer(State(state): State<AuthState>, request: Request, next: Next) -> Response {
    if let Some(expected) = state.token.as_ref() {
        let authorized = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_bearer)
            .is_some_and(|provided| {
                constant_time_eq(provided.as_bytes(), expected.expose_secret().as_bytes())
            });
        if !authorized {
            let mut response = (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            return response;
        }
    }
    next.run(request).await
}

/// Build the axum router serving MCP Streamable HTTP at the configured path.
pub fn build_router(server: TripMcpServer, http: &HttpSettings) -> Router {
    let bind_host = parse_bind_host(&http.bind)
        .map(|parts| parts.host)
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let mut allowed_hosts = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ];
    if !allowed_hosts.iter().any(|host| host == &bind_host) {
        allowed_hosts.push(bind_host);
    }
    let server_config = StreamableHttpServerConfig::default().with_allowed_hosts(allowed_hosts);
    let service: StreamableHttpService<TripMcpServer, LocalSessionManager> =
        StreamableHttpService::new(
            move || Ok(server.clone()),
            Default::default(),
            server_config,
        );
    let auth_state = AuthState {
        token: http.mcp_token.clone(),
    };
    Router::new()
        .route_service(&http.path, service)
        .layer(middleware::from_fn_with_state(auth_state, require_bearer))
}

/// Serve the MCP Streamable HTTP service on an already-bound listener.
pub async fn serve_http_on(
    listener: TcpListener,
    server: TripMcpServer,
    http: &HttpSettings,
) -> Result<(), HttpError> {
    validate_http_settings(http)?;
    let router = build_router(server, http);
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .map_err(HttpError::Server)
}

/// Validate config, bind the listener, and serve until shutdown/error.
pub async fn serve(config: &Config, server: TripMcpServer) -> Result<(), HttpError> {
    let Mode::Http(http) = &config.mode else {
        return Err(HttpError::NotHttpMode);
    };
    let listener = bind_listener(http).await?;
    if let Ok(addr) = listener.local_addr() {
        tracing::info!(
            bind = %addr,
            path = %http.path,
            mcp_bearer_auth = http.mcp_token.is_some(),
            "TRIP MCP Streamable HTTP listening"
        );
    }
    serve_http_on(listener, server, http).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(bind: &str) -> HttpSettings {
        HttpSettings {
            bind: bind.to_string(),
            path: "/mcp".to_string(),
            mcp_token: None,
            allow_unauthenticated_http: false,
        }
    }

    #[test]
    fn bind_parsing_and_loopback_detection() {
        assert!(parse_bind_host("127.0.0.1:3001").is_ok());
        assert!(parse_bind_host("localhost:3001").is_ok());
        assert!(parse_bind_host("[::1]:3001").is_ok());
        assert!(parse_bind_host("0.0.0.0:3001").is_ok());
        assert!(parse_bind_host("no-port").is_err());
        assert!(parse_bind_host("127.0.0.1:").is_err());
        assert!(parse_bind_host("127.0.0.1:notaport").is_err());
        assert!(parse_bind_host("::1:3001").is_err());
        assert!(is_loopback_host("localhost"));
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("127.0.0.2"));
        assert!(is_loopback_host("::1"));
        assert!(!is_loopback_host("0.0.0.0"));
        assert!(!is_loopback_host("trip.example"));
    }

    #[test]
    fn non_loopback_bind_requires_token_or_explicit_override() {
        let err = validate_http_settings(&settings("0.0.0.0:3001")).unwrap_err();
        assert!(matches!(err, HttpError::NonLoopbackWithoutAuth { .. }));
        let msg = err.to_string();
        assert!(msg.contains("non-loopback"));
        assert!(msg.contains("--mcp-token"));
        assert!(msg.contains("--allow-unauthenticated-http"));

        let mut with_token = settings("0.0.0.0:3001");
        with_token.mcp_token = Some(SecretString::from("secret-token"));
        assert!(validate_http_settings(&with_token).is_ok());

        let mut with_override = settings("0.0.0.0:3001");
        with_override.allow_unauthenticated_http = true;
        assert!(validate_http_settings(&with_override).is_ok());

        assert!(validate_http_settings(&settings("127.0.0.1:3001")).is_ok());
        assert!(validate_http_settings(&settings("localhost:3001")).is_ok());
        assert!(validate_http_settings(&settings("[::1]:3001")).is_ok());
    }
}
