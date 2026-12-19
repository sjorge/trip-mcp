use base64::Engine;
use rmcp::model::CallToolRequestParams;
use rmcp::{RoleClient, ServiceExt};
use secrecy::SecretString;
use serde_json::{json, Value};

use trip_mcp::config::{Auth, Config, Mode};
use trip_mcp::tools::registry::TripMcpServer;

fn args(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().expect("object arguments").clone()
}

fn live_config() -> Option<Config> {
    let api_url = std::env::var("TRIP_API_URL").ok()?;
    let token = std::env::var("TRIP_API_TOKEN").ok()?;
    Some(Config {
        mode: Mode::Stdio,
        api_url,
        auth: Auth::ApiToken(SecretString::from(token)),
        read_only: true,
        log_filter: "trip_mcp=warn".to_string(),
        warnings: Vec::new(),
    })
}

async fn call_result(
    client: &rmcp::service::RunningService<RoleClient, ()>,
    name: &'static str,
    arguments: Value,
) -> rmcp::model::CallToolResult {
    client
        .call_tool(CallToolRequestParams::new(name).with_arguments(args(arguments)))
        .await
        .expect("call_tool request")
}

async fn call_ok(
    client: &rmcp::service::RunningService<RoleClient, ()>,
    name: &'static str,
    arguments: Value,
) -> Value {
    let result = call_result(client, name, arguments).await;
    assert_eq!(
        result.is_error,
        Some(false),
        "live tool {name} failed: {result:?}"
    );
    result.structured_content.expect("structured output")
}

fn attachment_candidates(page: &Value, trip_id: i64, out: &mut Vec<(i64, i64)>) {
    for item in page["items"].as_array().into_iter().flatten() {
        for attachment in item["attachments"].as_array().into_iter().flatten() {
            if let Some(attachment_id) = attachment["id"].as_i64() {
                out.push((trip_id, attachment_id));
            }
        }
    }
}

/// Opt-in live check: scans real imported-trip attachments through the MCP
/// tool, asserts raw PDF bytes and extracted text, and prints only IDs, counts
/// and sizes (never filenames or contents). Skips cleanly without credentials.
#[tokio::test]
async fn live_trip_attachment_text_and_raw_round_trip() {
    let Some(config) = live_config() else {
        eprintln!("skipping live attachment test: set TRIP_API_URL and TRIP_API_TOKEN");
        return;
    };
    let (server_io, client_io) = tokio::io::duplex(1024 * 1024);
    let server = TripMcpServer::from_config(&config).expect("build live server");
    let server_task = tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server initialize");
        running.waiting().await.expect("server wait")
    });
    let client: rmcp::service::RunningService<RoleClient, ()> =
        ().serve(client_io).await.expect("client initialize");

    let trips = call_ok(
        &client,
        "list_trips",
        json!({"include_archived": true, "limit": 500}),
    )
    .await;
    let mut candidates = Vec::new();
    for trip in trips["items"].as_array().into_iter().flatten() {
        let Some(trip_id) = trip["id"].as_i64() else {
            continue;
        };
        let bookings = call_ok(
            &client,
            "list_bookings",
            json!({"trip_id": trip_id, "limit": 500}),
        )
        .await;
        attachment_candidates(&bookings, trip_id, &mut candidates);
        let items = call_ok(
            &client,
            "list_trip_items",
            json!({"trip_id": trip_id, "limit": 500}),
        )
        .await;
        attachment_candidates(&items, trip_id, &mut candidates);
    }

    let mut extracted_count = 0usize;
    let mut extraction_error_count = 0usize;
    let mut first_success: Option<(i64, i64, Value)> = None;
    for &(trip_id, attachment_id) in &candidates {
        let extracted = call_result(
            &client,
            "get_trip_attachment",
            json!({"trip_id": trip_id, "attachment_id": attachment_id}),
        )
        .await;
        if extracted.is_error == Some(true) {
            let error = extracted.structured_content.unwrap_or(Value::Null);
            if error["error"]["code"] == json!("pdf_text_extraction_failed") {
                extraction_error_count += 1;
                continue;
            }
            panic!("unexpected attachment error for trip {trip_id} attachment {attachment_id}: {error}");
        }
        let structured = extracted.structured_content.expect("structured attachment");
        let text = structured["text"].as_str().expect("extracted text");
        assert!(
            !text.trim().is_empty(),
            "expected non-empty extracted text for trip {trip_id} attachment {attachment_id}"
        );
        extracted_count += 1;
        if first_success.is_none() {
            first_success = Some((trip_id, attachment_id, structured));
        }
    }
    println!(
        "live attachment scan: candidates={} extracted={} extraction_errors={}",
        candidates.len(),
        extracted_count,
        extraction_error_count
    );

    let Some((trip_id, attachment_id, structured)) = first_success else {
        panic!(
            "expected at least one PDF attachment with extractable text on the live instance (candidates={})",
            candidates.len()
        );
    };
    let raw = call_ok(
        &client,
        "get_trip_attachment",
        json!({
            "trip_id": trip_id,
            "attachment_id": attachment_id,
            "extract_text": false,
            "include_raw": true
        }),
    )
    .await;
    assert_eq!(raw["trip_id"], json!(trip_id));
    assert_eq!(raw["attachment_id"], json!(attachment_id));
    let encoded = raw["raw_base64"].as_str().expect("raw_base64 string");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .expect("valid base64");
    assert!(
        bytes.starts_with(b"%PDF"),
        "expected %PDF bytes for trip {trip_id} attachment {attachment_id}"
    );
    assert_eq!(raw["size_bytes"], json!(bytes.len()));
    assert_eq!(
        raw["size_bytes"], structured["size_bytes"],
        "raw and extracted size must match"
    );
    assert_eq!(raw["content_type"], structured["content_type"]);
    println!(
        "live attachment raw round-trip: trip_id={trip_id} attachment_id={attachment_id} bytes={} text_chars={}",
        bytes.len(),
        structured["text"].as_str().map_or(0, str::len)
    );

    client.cancel().await.expect("cancel client");
    let _ = server_task.await;
}
