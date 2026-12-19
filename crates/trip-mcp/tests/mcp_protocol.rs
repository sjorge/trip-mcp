mod common;

use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{CallToolRequestParams, ErrorCode};
use rmcp::service::ServiceError;
use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use rmcp::{RoleClient, ServiceExt};
use secrecy::SecretString;
use serde_json::{json, Value};

use common::mock_http::{MockReply, MockServer};
use trip_mcp::config::{Auth, Config, Mode};
use trip_mcp::tools::registry::{register_placeholder_tool, ToolContext, TripMcpServer};
use trip_mcp::trip::client::TripClient;

fn config_for_url(api_url: &str) -> Config {
    Config {
        mode: Mode::Stdio,
        api_url: api_url.to_string(),
        auth: Auth::ApiToken(SecretString::from("synthetic-token")),
        read_only: true,
        log_filter: "trip_mcp=warn".to_string(),
        warnings: Vec::new(),
    }
}

fn placeholder_server_for_tests() -> TripMcpServer {
    let config = config_for_url("http://127.0.0.1:9");
    let client = Arc::new(TripClient::new(&config).expect("client"));
    let context = Arc::new(ToolContext::new(client, config.read_only));
    let router: ToolRouter<TripMcpServer> = register_placeholder_tool(ToolRouter::new());
    TripMcpServer::with_router(context, router)
}

fn args(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().expect("object arguments").clone()
}

#[tokio::test]
async fn in_process_client_can_initialize_list_call_and_receive_structured_errors() {
    let (server_io, client_io) = tokio::io::duplex(16 * 1024);
    let server = placeholder_server_for_tests();
    let server_task = tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server initialize");
        running.waiting().await.expect("server wait")
    });

    let client: rmcp::service::RunningService<RoleClient, ()> =
        ().serve(client_io).await.expect("client initialize");

    let peer_info = client.peer_info().expect("peer info");
    assert_eq!(
        peer_info.server_info.as_ref().expect("server info").name,
        "trip-mcp"
    );
    assert!(peer_info.capabilities.tools.is_some());
    assert!(peer_info
        .instructions
        .as_deref()
        .unwrap_or("")
        .contains("TRIP"));

    let tools_result = client.list_tools(None).await.expect("tools/list");
    assert!(tools_result.next_cursor.is_none());
    let placeholder = tools_result
        .tools
        .iter()
        .find(|tool| tool.name == "placeholder")
        .expect("placeholder tool listed");
    assert_eq!(
        placeholder.input_schema.get("type").and_then(Value::as_str),
        Some("object")
    );
    let properties = placeholder
        .input_schema
        .get("properties")
        .and_then(Value::as_object)
        .expect("schema properties");
    assert!(properties.contains_key("message"));
    assert!(properties.contains_key("fail"));
    let annotations = placeholder.annotations.as_ref().expect("annotations");
    assert_eq!(annotations.read_only_hint, Some(true));
    assert_eq!(annotations.destructive_hint, Some(false));

    let success = client
        .call_tool(
            CallToolRequestParams::new("placeholder")
                .with_arguments(args(json!({"message": "hello"}))),
        )
        .await
        .expect("call_tool success");
    assert_eq!(success.is_error, Some(false));
    let structured = success.structured_content.expect("structured content");
    assert_eq!(structured["ok"], json!(true));
    assert_eq!(structured["echo"], json!("hello"));
    assert_eq!(structured["read_only"], json!(true));
    assert!(!success.content.is_empty());

    let failure = client
        .call_tool(
            CallToolRequestParams::new("placeholder")
                .with_arguments(args(json!({"fail": "synthetic failure"}))),
        )
        .await
        .expect("tool-level error is still a call result");
    assert_eq!(failure.is_error, Some(true));
    let error = failure.structured_content.expect("structured error");
    assert_eq!(error["error"]["code"], json!("invalid_input"));
    assert_eq!(error["error"]["message"], json!("synthetic failure"));
    assert!(!failure.content.is_empty());

    let invalid_args = client
        .call_tool(
            CallToolRequestParams::new("placeholder")
                .with_arguments(args(json!({"unknown_field": 1}))),
        )
        .await
        .expect("invalid args return tool-level error");
    assert_eq!(invalid_args.is_error, Some(true));
    assert!(invalid_args
        .content
        .first()
        .and_then(|block| serde_json::to_value(block).ok())
        .map(|value| value
            .to_string()
            .contains("failed to deserialize parameters"))
        .unwrap_or(false));

    let unknown = client
        .call_tool(CallToolRequestParams::new("does_not_exist"))
        .await;
    match unknown {
        Err(ServiceError::McpError(err)) => assert_eq!(err.code, ErrorCode::INVALID_PARAMS),
        other => panic!("expected INVALID_PARAMS MCP error, got {other:?}"),
    }

    client.cancel().await.expect("client cancel");
    let _ = server_task.await;
}

#[tokio::test]
async fn stdio_smoke_test_lists_and_calls_tool_over_child_process() {
    let trip_list_fixture: Value =
        serde_json::from_str(include_str!("../test/fixtures/trip_list.json")).unwrap();
    let trip_detail_fixture: Value =
        serde_json::from_str(include_str!("../test/fixtures/trip_detail.json")).unwrap();
    let server = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/trips" => MockReply::json(200, trip_list_fixture.clone()),
        "/api/trips/101" => MockReply::json(200, trip_detail_fixture.clone()),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;
    let transport = TokioChildProcess::new(
        tokio::process::Command::new(env!("CARGO_BIN_EXE_trip-mcp")).configure(|cmd| {
            cmd.arg("stdio")
                .arg("--api-url")
                .arg(server.base_url())
                .arg("--api-token")
                .arg("synthetic-token")
                .env("RUST_LOG", "error");
        }),
    )
    .expect("spawn trip-mcp stdio");

    let client = ().serve(transport).await.expect("initialize over stdio");
    let tools = client
        .list_tools(None)
        .await
        .expect("list tools over stdio")
        .tools;
    assert!(tools.iter().any(|tool| tool.name == "list_trips"));
    assert!(tools.iter().any(|tool| tool.name == "get_trip"));
    assert!(!tools.iter().any(|tool| tool.name == "placeholder"));

    let result = client
        .call_tool(
            CallToolRequestParams::new("list_trips")
                .with_arguments(args(json!({"name_contains": "Spring"}))),
        )
        .await
        .expect("call list_trips over stdio");
    assert_eq!(result.is_error, Some(false));
    let structured = result.structured_content.expect("structured output");
    assert_eq!(structured["total"], json!(1));
    assert_eq!(structured["items"][0]["id"], json!(101));

    let detail = client
        .call_tool(
            CallToolRequestParams::new("get_trip").with_arguments(args(json!({"trip_id": 101}))),
        )
        .await
        .expect("call get_trip over stdio");
    assert_eq!(detail.is_error, Some(false));
    let detail = detail.structured_content.expect("structured detail");
    assert_eq!(detail["id"], json!(101));
    assert_eq!(detail["shared"], json!(false));
    assert_eq!(detail["days"][0]["item_count"], json!(1));
    let detail_text = detail.to_string();
    assert!(!detail_text.contains("Synthetic museum visit"));
    assert!(!detail_text.contains("Synthetic Hotel Booking"));
    assert!(!detail_text.contains("Synthetic place description"));

    let failure = client
        .call_tool(
            CallToolRequestParams::new("list_trips")
                .with_arguments(args(json!({"id_min": 10, "id_max": 5}))),
        )
        .await
        .expect("tool error over stdio");
    assert_eq!(failure.is_error, Some(true));
    assert_eq!(
        failure.structured_content.expect("structured error")["error"]["code"],
        json!("invalid_input")
    );

    client.cancel().await.expect("cancel child client");
}
