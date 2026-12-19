use std::error::Error;

use rmcp::service::ServerInitializeError;
use rmcp::ServiceExt;

use crate::tools::registry::TripMcpServer;

/// Run the MCP service over stdio. Protocol traffic is written to stdout;
/// logs use stderr (configured in `main`).
pub async fn serve(server: TripMcpServer) -> Result<(), Box<dyn Error + Send + Sync + 'static>> {
    let transport = rmcp::transport::stdio();
    let running = match server.serve(transport).await {
        Ok(running) => running,
        // A process launched without an MCP client (e.g. stdin closed) exits cleanly.
        Err(ServerInitializeError::ConnectionClosed(_)) => return Ok(()),
        Err(err) => return Err(Box::new(err)),
    };
    running.waiting().await?;
    Ok(())
}
