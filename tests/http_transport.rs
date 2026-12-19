mod common;

use std::net::SocketAddr;
use std::time::Duration;

use rmcp::model::CallToolRequestParams;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
};
use rmcp::ServiceExt;
use secrecy::SecretString;
use serde_json::{json, Value};

use common::mock_http::{MockReply, MockServer};
use trip_mcp::config::{Auth, Config, HttpSettings, Mode};
use trip_mcp::tools::registry::TripMcpServer;
use trip_mcp::transport::http::{bind_listener, serve_http_on, HttpError};

fn args(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().expect("object arguments").clone()
}

fn trip_config(api_url: &str) -> Config {
    Config {
        mode: Mode::Stdio,
        api_url: api_url.to_string(),
        auth: Auth::ApiToken(SecretString::from("trip-token")),
        read_only: true,
        log_filter: "trip_mcp=warn".to_string(),
        warnings: Vec::new(),
    }
}

async fn start_mock_trip() -> MockServer {
    let trip_list_fixture: Value =
        serde_json::from_str(include_str!("../test/fixtures/trip_list.json")).unwrap();
    let trip_detail_fixture: Value =
        serde_json::from_str(include_str!("../test/fixtures/trip_detail.json")).unwrap();
    MockServer::start(move |req, _| match req.path.as_str() {
        "/api/trips" => MockReply::json(200, trip_list_fixture.clone()),
        "/api/trips/101" => MockReply::json(200, trip_detail_fixture.clone()),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await
}

async fn spawn_http_server(
    server: TripMcpServer,
    path: &str,
    token: Option<&str>,
) -> (SocketAddr, tokio::task::JoinHandle<Result<(), HttpError>>) {
    let settings = HttpSettings {
        bind: "127.0.0.1:0".to_string(),
        path: path.to_string(),
        mcp_token: token.map(|value| SecretString::from(value.to_string())),
        allow_unauthenticated_http: false,
    };
    let listener = bind_listener(&settings).await.expect("bind listener");
    let addr = listener.local_addr().expect("local addr");
    let task = tokio::spawn(async move { serve_http_on(listener, server, &settings).await });
    (addr, task)
}

#[tokio::test]
async fn http_transport_token_rejection_path_override_sessions_and_real_client() {
    let trip_mock = start_mock_trip().await;
    let server = TripMcpServer::from_config(&trip_config(&trip_mock.base_url())).expect("server");
    let (addr, http_task) = spawn_http_server(server, "/custom-mcp", Some("mcp-secret")).await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    let initialize_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "raw-http-test", "version": "1.0"}
        }
    });

    // Path override: default /mcp is not served.
    let wrong_path = http
        .post(format!("http://{addr}/mcp"))
        .bearer_auth("mcp-secret")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .json(&initialize_body)
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_path.status().as_u16(), 404);

    // Token rejection: missing and wrong bearer tokens are both 401.
    let no_token = http
        .post(format!("http://{addr}/custom-mcp"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .json(&initialize_body)
        .send()
        .await
        .unwrap();
    assert_eq!(no_token.status().as_u16(), 401);
    assert_eq!(
        no_token
            .headers()
            .get("www-authenticate")
            .and_then(|v| v.to_str().ok()),
        Some("Bearer")
    );

    let bad_token = http
        .post(format!("http://{addr}/custom-mcp"))
        .bearer_auth("wrong-secret")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .json(&initialize_body)
        .send()
        .await
        .unwrap();
    assert_eq!(bad_token.status().as_u16(), 401);

    // Correct token initializes a session with streaming response headers.
    let ok = http
        .post(format!("http://{addr}/custom-mcp"))
        .bearer_auth("mcp-secret")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .json(&initialize_body)
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status().as_u16(), 200);
    assert!(
        ok.headers().get("mcp-session-id").is_some(),
        "session id header missing: {:?}",
        ok.headers()
    );
    let content_type = ok
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    assert!(
        content_type.starts_with("text/event-stream"),
        "expected streaming SSE response, got {content_type:?}"
    );
    let body = ok.text().await.unwrap();
    assert!(body.contains("trip-mcp"), "body: {body}");

    // Real MCP Streamable HTTP client with bearer auth.
    let client_wrong_transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(format!("http://{addr}/custom-mcp"))
            .auth_header("wrong-secret"),
    );
    let wrong_client = ().serve(client_wrong_transport).await;
    assert!(wrong_client.is_err(), "wrong token must fail initialize");

    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(format!("http://{addr}/custom-mcp"))
            .auth_header("mcp-secret"),
    );
    let client = ().serve(transport).await.expect("initialize over HTTP");
    assert_eq!(
        client
            .peer_info()
            .expect("peer info")
            .server_info
            .as_ref()
            .expect("server info")
            .name,
        "trip-mcp"
    );

    let tools = client.list_tools(None).await.expect("tools/list").tools;
    assert!(tools.iter().any(|tool| tool.name == "list_trips"));
    assert!(tools.iter().any(|tool| tool.name == "get_trip"));

    let listed = client
        .call_tool(
            CallToolRequestParams::new("list_trips")
                .with_arguments(args(json!({"name_contains": "Spring"}))),
        )
        .await
        .expect("list_trips over HTTP");
    assert_eq!(listed.is_error, Some(false));
    let listed = listed.structured_content.expect("structured list");
    assert_eq!(listed["total"], json!(1));
    assert_eq!(listed["items"][0]["id"], json!(101));

    let detail = client
        .call_tool(
            CallToolRequestParams::new("get_trip").with_arguments(args(json!({"trip_id": 101}))),
        )
        .await
        .expect("get_trip over HTTP");
    assert_eq!(detail.is_error, Some(false));
    let detail = detail.structured_content.expect("structured detail");
    assert_eq!(detail["id"], json!(101));
    assert_eq!(detail["shared"], json!(false));
    assert_eq!(detail["days"][0]["item_count"], json!(1));

    client.cancel().await.expect("cancel client");
    http_task.abort();
}

#[tokio::test]
async fn loopback_http_without_token_is_allowed() {
    let trip_mock = start_mock_trip().await;
    let server = TripMcpServer::from_config(&trip_config(&trip_mock.base_url())).expect("server");
    let (addr, http_task) = spawn_http_server(server, "/mcp", None).await;
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "raw-http-test", "version": "1.0"}
        }
    });
    let response = reqwest::Client::new()
        .post(format!("http://{addr}/mcp"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    http_task.abort();
}

#[test]
fn http_binary_refuses_non_loopback_without_token_or_override() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_trip-mcp"))
        .env_clear()
        .args([
            "http",
            "--bind",
            "0.0.0.0:0",
            "--api-url",
            "http://127.0.0.1:9",
            "--api-token",
            "synthetic-token",
        ])
        .output()
        .expect("run trip-mcp http");
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("non-loopback"), "{stderr}");
    assert!(stderr.contains("--mcp-token"), "{stderr}");
    assert!(stderr.contains("--allow-unauthenticated-http"), "{stderr}");
    assert!(!stderr.contains("synthetic-token"), "{stderr}");
}

#[test]
fn http_binary_rejects_invalid_bind_address() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_trip-mcp"))
        .env_clear()
        .args([
            "http",
            "--bind",
            "not-an-address",
            "--api-url",
            "http://127.0.0.1:9",
            "--api-token",
            "synthetic-token",
        ])
        .output()
        .expect("run trip-mcp http");
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("invalid bind address"), "{stderr}");
}
