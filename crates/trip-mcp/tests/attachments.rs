mod common;

use base64::Engine;
use rmcp::model::CallToolRequestParams;
use rmcp::{RoleClient, ServiceExt};
use secrecy::SecretString;
use serde_json::{json, Value};

use common::mock_http::{MockReply, MockServer};
use trip_mcp::config::{Auth, Config, Mode};
use trip_mcp::tools::registry::TripMcpServer;

const SAMPLE_PDF: &[u8] = include_bytes!("fixtures/sample_attachment.pdf");
const RKSJ_PDF: &[u8] = include_bytes!("fixtures/rksj_attachment.pdf");

fn args(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().expect("object arguments").clone()
}

fn test_config(api_url: &str) -> Config {
    Config {
        mode: Mode::Stdio,
        api_url: api_url.to_string(),
        auth: Auth::ApiToken(SecretString::from("synthetic-token")),
        read_only: true,
        log_filter: "trip_mcp=warn".to_string(),
        warnings: Vec::new(),
    }
}

async fn connect_attachment_mock() -> (
    rmcp::service::RunningService<RoleClient, ()>,
    tokio::task::JoinHandle<rmcp::service::QuitReason>,
    MockServer,
) {
    let sample = SAMPLE_PDF.to_vec();
    let mock = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/trips/901" => MockReply::json(
            200,
            json!({
                "id": 901,
                "name": "Synthetic Attachment Trip",
                "days": [],
                "places": [],
                "collaborators": [],
                "shared": false,
                "attachments": [
                    {
                        "id": 947,
                        "filename": "zeta.pdf",
                        "file_size": 300,
                        "stored_filename": "stored-zeta.pdf",
                        "uploaded_by": "owner"
                    },
                    {
                        "id": 946,
                        "filename": "Alpha.pdf",
                        "file_size": 200,
                        "stored_filename": "stored-alpha.pdf",
                        "uploaded_by": "owner"
                    },
                    {
                        "id": 941,
                        "filename": "example-reservation.pdf",
                        "file_size": 123,
                        "stored_filename": "stored-example.pdf",
                        "uploaded_by": "friend"
                    }
                ]
            }),
        ),
        "/api/trips/999" => MockReply::text(404, r#"{"detail":"Not found"}"#),
        "/api/trips/901/attachments/941/download" => {
            MockReply::bytes(200, "application/pdf", sample.clone()).with_header(
                "Content-Disposition",
                "attachment; filename=\"example-reservation.pdf\"",
            )
        }
        "/api/trips/901/attachments/942/download" => {
            MockReply::bytes(200, "application/pdf", b"this is not a pdf".to_vec())
        }
        "/api/trips/901/attachments/943/download" => MockReply::bytes(
            200,
            "application/pdf",
            b"%PDF-1.4\ntruncated corrupt data".to_vec(),
        ),
        "/api/trips/901/attachments/945/download" => {
            MockReply::bytes(200, "application/pdf", RKSJ_PDF.to_vec())
        }
        "/api/trips/901/attachments/403/download" => {
            MockReply::text(403, r#"{"detail":"Forbidden"}"#)
        }
        "/api/trips/901/attachments/404/download" => {
            MockReply::text(404, r#"{"detail":"Not found"}"#)
        }
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let config = test_config(&mock.base_url());
    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
    let server = TripMcpServer::from_config(&config).expect("build server");
    let server_task = tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server initialize");
        running.waiting().await.expect("server wait")
    });
    let client = ().serve(client_io).await.expect("client initialize");
    (client, server_task, mock)
}

async fn call(
    client: &rmcp::service::RunningService<RoleClient, ()>,
    arguments: Value,
) -> rmcp::model::CallToolResult {
    call_tool(client, "get_trip_attachment", arguments).await
}

async fn call_tool(
    client: &rmcp::service::RunningService<RoleClient, ()>,
    name: &'static str,
    arguments: Value,
) -> rmcp::model::CallToolResult {
    client
        .call_tool(CallToolRequestParams::new(name).with_arguments(args(arguments)))
        .await
        .expect("call_tool request")
}

fn structured(result: rmcp::model::CallToolResult) -> Value {
    assert_eq!(
        result.is_error,
        Some(false),
        "unexpected tool error: {result:?}"
    );
    result.structured_content.expect("structured output")
}

fn error_code(result: rmcp::model::CallToolResult) -> String {
    assert_eq!(result.is_error, Some(true), "expected error: {result:?}");
    result.structured_content.expect("structured error")["error"]["code"]
        .as_str()
        .expect("error code string")
        .to_string()
}

#[tokio::test]
async fn list_trip_attachments_filters_sorts_pages_and_counts_only() {
    let (client, server_task, mock) = connect_attachment_mock().await;

    let page =
        structured(call_tool(&client, "list_trip_attachments", json!({"trip_id": 901})).await);
    assert_eq!(
        page.as_object()
            .expect("page envelope")
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        std::collections::BTreeSet::from(["has_more", "items", "limit", "offset", "total"])
    );
    assert_eq!(page["total"], json!(3));
    assert_eq!(page["limit"], json!(20));
    assert_eq!(page["has_more"], json!(false));
    assert_eq!(
        page["items"]
            .as_array()
            .expect("items array")
            .iter()
            .map(|item| item["filename"].as_str().expect("filename"))
            .collect::<Vec<_>>(),
        vec!["Alpha.pdf", "example-reservation.pdf", "zeta.pdf"]
    );
    for item in page["items"].as_array().expect("items array") {
        let keys: std::collections::BTreeSet<&str> = item
            .as_object()
            .expect("attachment object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            std::collections::BTreeSet::from(["file_size", "filename", "id"])
        );
    }
    assert_eq!(
        mock.requests()[0].path,
        "/api/trips/901",
        "list_trip_attachments should fetch the trip detail route"
    );
    assert_eq!(
        mock.requests()[0]
            .headers
            .get("x-api-token")
            .map(String::as_str),
        Some("synthetic-token")
    );

    let filtered = structured(
        call_tool(
            &client,
            "list_trip_attachments",
            json!({"trip_id": 901, "filename_contains": "RESERVATION"}),
        )
        .await,
    );
    assert_eq!(filtered["total"], json!(1));
    assert_eq!(filtered["items"][0]["id"], json!(941));

    let by_ids = structured(
        call_tool(
            &client,
            "list_trip_attachments",
            json!({"trip_id": 901, "ids": [947, 941]}),
        )
        .await,
    );
    assert_eq!(by_ids["total"], json!(2));
    assert_eq!(
        by_ids["items"]
            .as_array()
            .expect("items array")
            .iter()
            .map(|item| item["id"].as_i64().expect("id"))
            .collect::<Vec<_>>(),
        vec![941, 947]
    );

    let paged = structured(
        call_tool(
            &client,
            "list_trip_attachments",
            json!({"trip_id": 901, "limit": 1, "offset": 1}),
        )
        .await,
    );
    assert_eq!(paged["total"], json!(3));
    assert_eq!(paged["items"].as_array().expect("items").len(), 1);
    assert_eq!(paged["items"][0]["id"], json!(941));
    assert_eq!(paged["has_more"], json!(true));
    assert_eq!(paged["offset"], json!(1));
    assert_eq!(paged["limit"], json!(1));

    let count_only = structured(
        call_tool(
            &client,
            "list_trip_attachments",
            json!({"trip_id": 901, "filename_contains": "a", "limit": 0}),
        )
        .await,
    );
    assert_eq!(count_only["total"], json!(3));
    assert_eq!(count_only["items"], json!([]));
    assert_eq!(count_only["limit"], json!(0));
    assert_eq!(count_only["has_more"], json!(true));

    let requests_before = mock.request_count();
    let over_limit = call_tool(
        &client,
        "list_trip_attachments",
        json!({"trip_id": 901, "limit": 501}),
    )
    .await;
    assert_eq!(error_code(over_limit), "invalid_input");
    assert_eq!(mock.request_count(), requests_before);

    let missing = call_tool(&client, "list_trip_attachments", json!({"trip_id": 999})).await;
    assert_eq!(error_code(missing), "not_found");

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn attachment_defaults_to_extracted_text_and_downloads_exact_path() {
    let (client, server_task, mock) = connect_attachment_mock().await;
    let result = structured(call(&client, json!({"trip_id": 901, "attachment_id": 941})).await);
    assert_eq!(result["trip_id"], json!(901));
    assert_eq!(result["attachment_id"], json!(941));
    assert_eq!(result["filename"], json!("example-reservation.pdf"));
    assert_eq!(result["content_type"], json!("application/pdf"));
    assert_eq!(result["size_bytes"], json!(SAMPLE_PDF.len()));
    assert!(result["text"]
        .as_str()
        .expect("text string")
        .contains("Synthetic attachment text"));
    assert!(result.get("raw_base64").is_none());
    assert!(result.get("text_extraction_error").is_none());

    let requests = mock.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/api/trips/901/attachments/941/download");
    assert_eq!(
        requests[0].headers.get("x-api-token").map(String::as_str),
        Some("synthetic-token")
    );

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn attachment_include_raw_round_trips_bytes_and_can_skip_text() {
    let (client, server_task, _mock) = connect_attachment_mock().await;
    let with_raw = structured(
        call(
            &client,
            json!({"trip_id": 901, "attachment_id": 941, "extract_text": false, "include_raw": true}),
        )
        .await,
    );
    let encoded = with_raw["raw_base64"].as_str().expect("raw_base64 string");
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .expect("valid base64");
    assert_eq!(decoded, SAMPLE_PDF);
    assert_eq!(with_raw["size_bytes"], json!(SAMPLE_PDF.len()));
    assert!(with_raw.get("text").is_none());

    let metadata_only = structured(
        call(
            &client,
            json!({"trip_id": 901, "attachment_id": 941, "extract_text": false}),
        )
        .await,
    );
    assert_eq!(metadata_only["trip_id"], json!(901));
    assert_eq!(metadata_only["attachment_id"], json!(941));
    assert!(metadata_only.get("text").is_none());
    assert!(metadata_only.get("raw_base64").is_none());

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn attachment_extraction_failures_follow_structured_error_or_raw_fallback() {
    let (client, server_task, _mock) = connect_attachment_mock().await;

    let failed = call(&client, json!({"trip_id": 901, "attachment_id": 942})).await;
    assert_eq!(error_code(failed), "pdf_text_extraction_failed");

    let failed_corrupt = call(&client, json!({"trip_id": 901, "attachment_id": 943})).await;
    assert_eq!(error_code(failed_corrupt), "pdf_text_extraction_failed");

    let rksj = structured(call(&client, json!({"trip_id": 901, "attachment_id": 945})).await);
    assert_eq!(rksj["size_bytes"], json!(RKSJ_PDF.len()));
    assert!(rksj["text"]
        .as_str()
        .expect("text string")
        .contains("Aあ語"));
    assert!(rksj.get("text_extraction_error").is_none());

    let raw_fallback = structured(
        call(
            &client,
            json!({"trip_id": 901, "attachment_id": 942, "include_raw": true}),
        )
        .await,
    );
    assert!(raw_fallback["text_extraction_error"]
        .as_str()
        .is_some_and(|message| !message.is_empty()));
    assert!(raw_fallback.get("text").is_none());
    let encoded = raw_fallback["raw_base64"]
        .as_str()
        .expect("raw_base64 string");
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("valid base64"),
        b"this is not a pdf"
    );

    let forbidden = call(&client, json!({"trip_id": 901, "attachment_id": 403})).await;
    assert_eq!(error_code(forbidden), "forbidden");
    let missing = call(&client, json!({"trip_id": 901, "attachment_id": 404})).await;
    assert_eq!(error_code(missing), "not_found");

    client.cancel().await.unwrap();
    let _ = server_task.await;
}
