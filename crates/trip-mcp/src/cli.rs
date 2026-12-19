use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

/// Command-line interface for `trip-mcp`.
///
/// CLI flags always take precedence over environment variables. Environment
/// resolution is implemented in `crate::config` so precedence and validation
/// are testable without mutating process-global state.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "trip-mcp",
    version,
    about = "MCP server exposing the TRIP travel API",
    long_about = "Expose the TRIP travel API through MCP over stdio or Streamable HTTP."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// Run as a local MCP stdio server (logs go to stderr).
    Stdio(StdioArgs),
    /// Run as an MCP Streamable HTTP server.
    Http(HttpArgs),
}

#[derive(Debug, Clone, Args)]
pub struct StdioArgs {
    #[command(flatten)]
    pub common: CommonArgs,
}

#[derive(Debug, Clone, Args)]
pub struct HttpArgs {
    #[command(flatten)]
    pub common: CommonArgs,

    /// Address to bind the HTTP server to (default: 127.0.0.1:3001).
    #[arg(long, value_name = "ADDR")]
    pub bind: Option<String>,

    /// HTTP path serving MCP Streamable HTTP (default: /mcp).
    #[arg(long, value_name = "PATH")]
    pub http_path: Option<String>,

    /// Optional bearer token required by the MCP HTTP endpoint.
    #[arg(long, value_name = "TOKEN")]
    pub mcp_token: Option<String>,

    /// Explicitly allow binding a non-loopback address without an MCP bearer token.
    #[arg(long)]
    pub allow_unauthenticated_http: bool,
}

#[derive(Debug, Clone, Args)]
pub struct CommonArgs {
    /// `TRIP` base URL, e.g. `http://127.0.0.1:8080` (env: `TRIP_API_URL`).
    #[arg(long, value_name = "URL")]
    pub api_url: Option<String>,

    /// `TRIP` API token (env: `TRIP_API_TOKEN`).
    #[arg(long, value_name = "TOKEN")]
    pub api_token: Option<String>,

    /// Read the `TRIP` API token from a file (trailing newline stripped).
    #[arg(long, value_name = "PATH")]
    pub api_token_file: Option<PathBuf>,

    /// `TRIP` username for password login (env: `TRIP_USERNAME`).
    #[arg(long, value_name = "USERNAME")]
    pub username: Option<String>,

    /// `TRIP` password for login (env: `TRIP_PASSWORD`).
    #[arg(long, value_name = "PASSWORD")]
    pub password: Option<String>,

    /// Read the `TRIP` password from a file (trailing newline stripped).
    #[arg(long, value_name = "PATH")]
    pub password_file: Option<PathBuf>,

    /// Register only read-only tools; write tools disappear from `tools/list`.
    #[arg(long)]
    pub read_only: bool,

    /// Log filter (env: `RUST_LOG`; default: `trip_mcp=info,warn`).
    #[arg(long, value_name = "FILTER")]
    pub log_level: Option<String>,
}
