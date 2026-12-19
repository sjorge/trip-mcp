use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{CallToolRequestParams, ErrorCode};
use rmcp::service::ServiceError;
use rmcp::{RoleClient, ServiceExt};
use schemars::JsonSchema;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use trip_mcp::config::{Auth, Config, Mode};
use trip_mcp::tools::registry::{
    register_domains, register_tool, ToolContext, ToolError, ToolSpec, TripMcpServer,
};
use trip_mcp::trip::client::TripClient;
use trip_mcp::trip::error::{ApiErrorDetail, TripError};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TestInput {
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    reject: bool,
    #[serde(default)]
    backend_fail: bool,
}

#[derive(Debug, Serialize)]
struct TestOutput {
    ok: bool,
    value: Option<String>,
}

async fn test_handler(
    _context: Arc<ToolContext>,
    input: TestInput,
) -> Result<TestOutput, ToolError> {
    if input.reject {
        return Err(ToolError::rejected_update(
            "contradictory update options: omitted vs null vs value",
        ));
    }
    if input.backend_fail {
        return Err(ToolError::from(TripError::Api {
            status: 500,
            detail: ApiErrorDetail::Message("Failed to update synthetic resource".into()),
        }));
    }
    Ok(TestOutput {
        ok: true,
        value: input.value,
    })
}

fn add_test_reads(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    register_tool(
        router,
        ToolSpec::read(
            "test_read",
            "Synthetic read tool for registry gating tests.",
        ),
        test_handler,
    )
}

fn add_test_writes(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::write(
            "test_write",
            "Synthetic additive write tool with an explicit update error style.",
        ),
        test_handler,
    );
    register_tool(
        router,
        ToolSpec::destructive_write(
            "test_delete",
            "Synthetic destructive delete tool for annotation/gating tests.",
        ),
        test_handler,
    )
}

fn base_config(api_url: &str, read_only: bool) -> Config {
    Config {
        mode: Mode::Stdio,
        api_url: api_url.to_string(),
        auth: Auth::ApiToken(SecretString::from("synthetic-token")),
        read_only,
        log_filter: "trip_mcp=warn".to_string(),
        warnings: Vec::new(),
    }
}

fn gated_server(read_only: bool) -> TripMcpServer {
    let config = base_config("http://127.0.0.1:9", read_only);
    let client = Arc::new(TripClient::new(&config).expect("client"));
    let context = Arc::new(ToolContext::new(client, read_only));
    let router = register_domains(ToolRouter::new(), &context, add_test_reads, add_test_writes);
    TripMcpServer::with_router(context, router)
}

async fn connect(
    server: TripMcpServer,
) -> (
    rmcp::service::RunningService<RoleClient, ()>,
    tokio::task::JoinHandle<rmcp::service::QuitReason>,
) {
    let (server_io, client_io) = tokio::io::duplex(32 * 1024);
    let server_task = tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server initialize");
        running.waiting().await.expect("server wait")
    });
    let client = ().serve(client_io).await.expect("client initialize");
    (client, server_task)
}

fn args(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().expect("object arguments").clone()
}

#[tokio::test]
async fn default_mode_registers_reads_and_writes_with_annotation_conventions() {
    let (client, server_task) = connect(gated_server(false)).await;
    let tools = client.list_tools(None).await.unwrap().tools;
    let mut names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["test_delete", "test_read", "test_write"]);

    let by_name: std::collections::HashMap<&str, &rmcp::model::Tool> = tools
        .iter()
        .map(|tool| (tool.name.as_ref(), tool))
        .collect();
    let read_ann = by_name["test_read"].annotations.as_ref().unwrap();
    assert_eq!(read_ann.read_only_hint, Some(true));
    assert_eq!(read_ann.destructive_hint, Some(false));
    assert_eq!(read_ann.idempotent_hint, Some(true));

    let write_ann = by_name["test_write"].annotations.as_ref().unwrap();
    assert_eq!(write_ann.read_only_hint, Some(false));
    assert_eq!(write_ann.destructive_hint, Some(false));

    let delete_ann = by_name["test_delete"].annotations.as_ref().unwrap();
    assert_eq!(delete_ann.read_only_hint, Some(false));
    assert_eq!(delete_ann.destructive_hint, Some(true));

    let read_result = client
        .call_tool(
            CallToolRequestParams::new("test_read")
                .with_arguments(args(json!({"value": "read-ok"}))),
        )
        .await
        .unwrap();
    assert_eq!(read_result.is_error, Some(false));
    assert_eq!(
        read_result.structured_content.unwrap(),
        json!({"ok": true, "value": "read-ok"})
    );

    let write_result = client
        .call_tool(
            CallToolRequestParams::new("test_write")
                .with_arguments(args(json!({"value": "written"}))),
        )
        .await
        .unwrap();
    assert_eq!(write_result.is_error, Some(false));
    assert_eq!(
        write_result.structured_content.unwrap(),
        json!({"ok": true, "value": "written"})
    );

    let delete_result = client
        .call_tool(CallToolRequestParams::new("test_delete"))
        .await
        .unwrap();
    assert_eq!(delete_result.is_error, Some(false));

    // reusable rejected-update structured error style.
    let rejected = client
        .call_tool(
            CallToolRequestParams::new("test_write").with_arguments(args(json!({"reject": true}))),
        )
        .await
        .unwrap();
    assert_eq!(rejected.is_error, Some(true));
    let rejected = rejected.structured_content.unwrap();
    assert_eq!(rejected["error"]["code"], json!("invalid_update"));
    assert!(rejected["error"]["message"]
        .as_str()
        .unwrap()
        .contains("contradictory update options"));

    // reusable backend-failure structured error style.
    let backend_failed = client
        .call_tool(
            CallToolRequestParams::new("test_write")
                .with_arguments(args(json!({"backend_fail": true}))),
        )
        .await
        .unwrap();
    assert_eq!(backend_failed.is_error, Some(true));
    let backend_failed = backend_failed.structured_content.unwrap();
    assert_eq!(backend_failed["error"]["code"], json!("trip_api_error"));
    assert!(backend_failed["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Failed to update synthetic resource"));

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn read_only_mode_omits_writes_from_list_and_direct_calls_are_unknown_tools() {
    let (client, server_task) = connect(gated_server(true)).await;
    let tools = client.list_tools(None).await.unwrap().tools;
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    assert_eq!(names, vec!["test_read"]);
    assert!(!names.contains(&"test_write"));
    assert!(!names.contains(&"test_delete"));

    for write_tool in ["test_write", "test_delete"] {
        let result = client
            .call_tool(CallToolRequestParams::new(write_tool))
            .await;
        match result {
            Err(ServiceError::McpError(err)) => {
                assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
                assert!(
                    err.message.to_lowercase().contains("tool not found"),
                    "unexpected message: {}",
                    err.message
                );
            }
            other => panic!("expected unknown-tool protocol error for {write_tool}, got {other:?}"),
        }
    }

    let read_result = client
        .call_tool(
            CallToolRequestParams::new("test_read")
                .with_arguments(args(json!({"value": "still-readable"}))),
        )
        .await
        .unwrap();
    assert_eq!(read_result.is_error, Some(false));

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn read_only_production_server_keeps_search_and_resolve_read_tools() {
    let read_only_names = [
        "get_checklist",
        "get_packing_list",
        "get_places",
        "get_trip",
        "get_trip_attachment",
        "get_trip_balance",
        "get_trip_days",
        "get_trip_share",
        "list_bookings",
        "list_categories",
        "list_checklists",
        "list_packing_lists",
        "list_pending_invitations",
        "list_places",
        "list_trip_attachments",
        "list_trip_items",
        "list_trips",
        "resolve_places",
        "search_places",
    ];
    for read_only in [true, false] {
        let config = base_config("http://127.0.0.1:9", read_only);
        let server = TripMcpServer::from_config(&config).expect("production server");
        let (client, server_task) = connect(server).await;
        let tools = client.list_tools(None).await.unwrap().tools;
        let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        for read_tool in read_only_names {
            assert!(names.contains(&read_tool), "missing read tool {read_tool}");
            let tool = tools.iter().find(|t| t.name == read_tool).unwrap();
            let annotations = tool.annotations.as_ref().expect("annotations");
            assert_eq!(annotations.read_only_hint, Some(true));
            assert_eq!(annotations.destructive_hint, Some(false));
        }
        if read_only {
            assert_eq!(names.len(), read_only_names.len());
            assert!(!names.contains(&"create_trip"));
        } else {
            assert!(names.len() > read_only_names.len());
            assert!(names.contains(&"create_trip"));
            assert!(names.contains(&"delete_trip"));
            let delete_trip = tools.iter().find(|t| t.name == "delete_trip").unwrap();
            let annotations = delete_trip.annotations.as_ref().unwrap();
            assert_eq!(annotations.read_only_hint, Some(false));
            assert_eq!(annotations.destructive_hint, Some(true));
        }
        client.cancel().await.unwrap();
        let _ = server_task.await;
    }
}
