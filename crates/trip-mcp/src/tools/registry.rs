use std::future::Future;
use std::sync::Arc;

use rmcp::handler::server::router::tool::{ToolRoute, ToolRouter};
use rmcp::handler::server::tool::{schema_for_input, ToolCallContext};
use rmcp::model::{
    CallToolResponse, CallToolResult, ContentBlock, Implementation, ServerCapabilities,
    ServerConfig, Tool, ToolAnnotations,
};
use rmcp::ServerHandler;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;

use crate::config::Config;
use crate::trip::client::TripClient;
use crate::trip::error::TripError;

/// Shared runtime context passed to every tool handler.
#[derive(Clone)]
pub struct ToolContext {
    pub client: Arc<TripClient>,
    pub read_only: bool,
}

impl ToolContext {
    pub fn new(client: Arc<TripClient>, read_only: bool) -> Self {
        Self { client, read_only }
    }

    pub fn from_config(config: &Config) -> Result<Self, TripError> {
        let client = Arc::new(TripClient::new(config)?);
        Ok(Self {
            client,
            read_only: config.read_only,
        })
    }
}

/// Reusable tool-level error style: returned as an MCP tool result with
/// `isError: true` and structured `{ "error": { "code", "message" } }` JSON.
#[derive(Debug, Error)]
pub enum ToolError {
    #[error("{0}")]
    Validation(String),

    /// Rejected patch/update semantics (contradictory arguments, unsupported
    /// clear, required hidden fields, etc.) before calling the backend.
    #[error("{0}")]
    RejectedUpdate(String),

    #[error("{0}")]
    NotFound(String),

    #[error("{0}")]
    PdfTextExtractionFailed(String),

    #[error(transparent)]
    Trip(#[from] TripError),

    #[error("internal tool error: {0}")]
    Internal(String),
}

impl ToolError {
    pub fn validation(message: impl Into<String>) -> Self {
        ToolError::Validation(message.into())
    }

    /// Reusable error for contradictory or unsupported update/patch inputs.
    pub fn rejected_update(message: impl Into<String>) -> Self {
        ToolError::RejectedUpdate(message.into())
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        ToolError::NotFound(message.into())
    }

    pub fn internal(message: impl Into<String>) -> Self {
        ToolError::Internal(message.into())
    }

    pub fn pdf_text_extraction_failed(message: impl Into<String>) -> Self {
        ToolError::PdfTextExtractionFailed(message.into())
    }

    pub fn code(&self) -> &'static str {
        match self {
            ToolError::Validation(_) => "invalid_input",
            ToolError::RejectedUpdate(_) => "invalid_update",
            ToolError::NotFound(_) => "not_found",
            ToolError::PdfTextExtractionFailed(_) => "pdf_text_extraction_failed",
            ToolError::Trip(err) => err.code(),
            ToolError::Internal(_) => "internal_error",
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "error": {
                "code": self.code(),
                "message": self.to_string(),
            }
        })
    }

    pub fn into_result(self) -> CallToolResult {
        CallToolResult::structured_error(self.to_json())
    }
}

/// Tool definition metadata and annotation convention.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: String,
    pub read_only: bool,
    pub destructive: bool,
    pub idempotent: bool,
    pub open_world: bool,
}

impl ToolSpec {
    /// Annotation convention:
    /// - read tools: `readOnlyHint=true`, `destructiveHint=false`
    /// - additive/modifying writes: `readOnlyHint=false`, `destructiveHint=false`
    /// - delete/revoke/cascade writes: `readOnlyHint=false`, `destructiveHint=true`
    ///
    /// Delete/revoke operations rely on host approval via destructive
    /// annotations; tools must not treat a model-supplied confirmation boolean
    /// as a security control.
    ///
    /// Read-only tool: does not mutate TRIP (may query configured provider for
    /// search/resolve tools).
    pub fn read(name: &'static str, description: impl Into<String>) -> Self {
        Self {
            name,
            description: description.into(),
            read_only: true,
            destructive: false,
            idempotent: true,
            open_world: false,
        }
    }

    /// Additive or modifying write tool (non-destructive).
    pub fn write(name: &'static str, description: impl Into<String>) -> Self {
        Self {
            name,
            description: description.into(),
            read_only: false,
            destructive: false,
            idempotent: false,
            open_world: false,
        }
    }

    /// Delete/revoke or cascade-destructive write tool (carries
    /// `destructiveHint=true` for host approval prompts).
    pub fn destructive_write(name: &'static str, description: impl Into<String>) -> Self {
        Self {
            name,
            description: description.into(),
            read_only: false,
            destructive: true,
            idempotent: false,
            open_world: false,
        }
    }

    #[must_use]
    pub fn with_open_world(mut self, open_world: bool) -> Self {
        self.open_world = open_world;
        self
    }

    #[must_use]
    pub fn with_idempotent(mut self, idempotent: bool) -> Self {
        self.idempotent = idempotent;
        self
    }

    fn annotations(&self) -> ToolAnnotations {
        ToolAnnotations::new()
            .read_only(self.read_only)
            .destructive(self.destructive)
            .idempotent(self.idempotent)
            .open_world(self.open_world)
    }
}

/// Domain modules use this helper to add a typed async tool route. Inputs are
/// validated/deserialized from MCP arguments; outputs become structured content.
///
/// # Panics
///
/// Panics if the static input type does not produce a valid root-object JSON
/// schema; every registered `Input` is a struct derived with `JsonSchema`, so a
/// failure is a programming error.
pub fn register_tool<Input, Output, Handler, Fut>(
    mut router: ToolRouter<TripMcpServer>,
    spec: ToolSpec,
    handler: Handler,
) -> ToolRouter<TripMcpServer>
where
    Input: DeserializeOwned + JsonSchema + Send + 'static,
    Output: Serialize + 'static,
    Handler: Fn(Arc<ToolContext>, Input) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Result<Output, ToolError>> + Send + 'static,
{
    // NOTE: tool input structs are derived with JsonSchema, so a non-object root
    // schema is a programming error.
    let schema = schema_for_input::<Input>()
        .unwrap_or_else(|err| panic!("invalid input schema for tool '{}': {err}", spec.name));
    let annotations = spec.annotations();
    let tool = Tool::new(spec.name, spec.description, schema).with_annotations(annotations);
    let route = ToolRoute::new_dyn(
        tool,
        move |mut call_context: ToolCallContext<'_, TripMcpServer>| {
            let context = call_context.service.context.clone();
            let arguments = call_context.arguments.take().unwrap_or_default();
            let handler = handler.clone();
            Box::pin(async move {
                let input: Input =
                    match serde_json::from_value(serde_json::Value::Object(arguments)) {
                        Ok(input) => input,
                        Err(err) => {
                            let message = format!("failed to deserialize parameters: {err}");
                            return Ok(
                                CallToolResult::error(vec![ContentBlock::text(message)]).into()
                            );
                        }
                    };
                let result: CallToolResult = match handler(context, input).await {
                    Ok(output) => match serde_json::to_value(output) {
                        Ok(value) => CallToolResult::structured(value),
                        Err(err) => {
                            ToolError::internal(format!("failed to serialize tool output: {err}"))
                                .into_result()
                        }
                    },
                    Err(err) => err.into_result(),
                };
                Ok(CallToolResponse::from(result))
            })
        },
    );
    router.add_route(route);
    router
}

/// MCP server service holding the shared context and composed tool router.
#[derive(Clone)]
pub struct TripMcpServer {
    pub context: Arc<ToolContext>,
    pub tool_router: ToolRouter<TripMcpServer>,
}

impl TripMcpServer {
    pub fn new(context: Arc<ToolContext>) -> Self {
        let tool_router = compose_router(&context);
        Self {
            context,
            tool_router,
        }
    }

    /// Construct a server with an explicitly supplied tool router (used by
    /// core protocol tests and future customization).
    pub fn with_router(context: Arc<ToolContext>, tool_router: ToolRouter<TripMcpServer>) -> Self {
        Self {
            context,
            tool_router,
        }
    }

    pub fn from_config(config: &Config) -> Result<Self, TripError> {
        let context = Arc::new(ToolContext::from_config(config)?);
        Ok(Self::new(context))
    }
}

/// Apply the read/write capability gate: read registrations are always
/// applied; write registrations are applied only when `context.read_only` is
/// false. In read-only mode write tools are not registered at all, so they are
/// absent from `tools/list` and direct calls resolve as unknown tools.
pub fn register_domains<ReadRegistrar, WriteRegistrar>(
    router: ToolRouter<TripMcpServer>,
    context: &ToolContext,
    register_reads: ReadRegistrar,
    register_writes: WriteRegistrar,
) -> ToolRouter<TripMcpServer>
where
    ReadRegistrar: FnOnce(ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer>,
    WriteRegistrar: FnOnce(ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer>,
{
    let router = register_reads(router);
    if context.read_only {
        return router;
    }
    register_writes(router)
}

fn register_all_read_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = crate::tools::trips::register_read_tools(router);
    let router = crate::tools::days::register_read_tools(router);
    let router = crate::tools::bookings::register_read_tools(router);
    let router = crate::tools::attachments::register_read_tools(router);
    let router = crate::tools::items::register_read_tools(router);
    let router = crate::tools::places::register_read_tools(router);
    let router = crate::tools::categories::register_read_tools(router);
    let router = crate::tools::social::register_read_tools(router);
    crate::tools::lists::register_read_tools(router)
}

fn register_all_write_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = crate::tools::trips::register_write_tools(router);
    let router = crate::tools::days::register_write_tools(router);
    let router = crate::tools::items::register_write_tools(router);
    let router = crate::tools::bookings::register_write_tools(router);
    let router = crate::tools::places::register_write_tools(router);
    let router = crate::tools::categories::register_write_tools(router);
    let router = crate::tools::lists::register_write_tools(router);
    crate::tools::social::register_write_tools(router)
}

/// Compose domain read/write registration functions into one router.
fn compose_router(context: &ToolContext) -> ToolRouter<TripMcpServer> {
    register_domains(
        ToolRouter::new(),
        context,
        register_all_read_tools,
        register_all_write_tools,
    )
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceholderInput {
    #[serde(default)]
    #[schemars(description = "Optional text to echo back")]
    pub message: Option<String>,
    #[serde(default)]
    #[schemars(description = "If set, return a structured tool error with this message")]
    pub fail: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PlaceholderOutput {
    pub ok: bool,
    pub echo: String,
    pub read_only: bool,
}

/// Test-only helper kept for MCP core protocol tests; not composed into the
/// production tool router.
pub fn register_placeholder_tool(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    register_tool(
        router,
        ToolSpec::read(
            "placeholder",
            "Placeholder test tool for MCP core registration and error tests.",
        ),
        |context: Arc<ToolContext>, input: PlaceholderInput| async move {
            if let Some(message) = input.fail {
                return Err(ToolError::validation(message));
            }
            Ok(PlaceholderOutput {
                ok: true,
                echo: input.message.unwrap_or_default(),
                read_only: context.read_only,
            })
        },
    )
}

#[allow(clippy::unused_async_trait_impl)]
#[rmcp::tool_handler(router = self.tool_router)]
impl ServerHandler for TripMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "trip-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "TRIP travel API MCP server. Default responses are compact summaries; use targeted detail tools for depth. Use exact tool names and never request limits above tool maxima (get_trip_days max 25, list tools max 500, get_places max 200 IDs); page with offset while has_more=true. get_trip_days requires trip_id plus a selector: call get_trip first and pass its day IDs (days[].id) in chunks of at most 25 with limit 25; do not pass trip_id alone, do not fetch days one at a time, and do not use day_id_min/day_id_max as an all-days shortcut. Call list_bookings once per trip, or once with day_ids for selected days; do not call it per day with only trip_id. list_bookings aggregates repeated booking rows by default; rows[].id values are raw booking_id values for update_booking/delete_booking, which act on one row at a time. Booking/item metadata already includes attachment IDs; use get_trip_attachment only for attachment content needed to answer the task, and use list_trip_attachments only when a trip-wide attachment list is needed.",
            )
    }
}
