use clap::Parser;
use tracing_subscriber::EnvFilter;

use trip_mcp::cli::Cli;
use trip_mcp::config::{Config, Mode};
use trip_mcp::tools::registry::TripMcpServer;

fn init_logging(filter: &str) {
    let env_filter = EnvFilter::try_new(filter).unwrap_or_else(|err| {
        eprintln!("error: invalid log filter: {err}");
        std::process::exit(2);
    });
    tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let config = match Config::resolve(cli) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(2);
        }
    };

    init_logging(&config.log_filter);

    for warning in &config.warnings {
        tracing::warn!("{warning}");
    }

    tracing::info!(
        transport = config.mode.transport_name(),
        auth = config.auth.kind(),
        read_only = config.read_only,
        api_url = %config.api_url,
        "trip-mcp configuration loaded"
    );

    match &config.mode {
        Mode::Stdio => {
            let server = match TripMcpServer::from_config(&config) {
                Ok(server) => server,
                Err(err) => {
                    eprintln!("error: {err}");
                    std::process::exit(2);
                }
            };
            if let Err(err) = trip_mcp::transport::stdio::serve(server).await {
                eprintln!("error: {err}");
                std::process::exit(1);
            }
        }
        Mode::Http(_) => {
            let server = match TripMcpServer::from_config(&config) {
                Ok(server) => server,
                Err(err) => {
                    eprintln!("error: {err}");
                    std::process::exit(2);
                }
            };
            if let Err(err) = trip_mcp::transport::http::serve(&config, server).await {
                eprintln!("error: {err}");
                std::process::exit(2);
            }
        }
    }
}
