mod common;

use std::collections::{BTreeMap, BTreeSet};

use rmcp::model::{CallToolRequestParams, ErrorCode};
use rmcp::service::ServiceError;
use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use rmcp::{RoleClient, ServiceExt};
use secrecy::SecretString;
use serde_json::{json, Value};

use common::mock_http::{MockReply, MockServer, RecordedRequest};
use trip_mcp::config::{Auth, Config, Mode};
use trip_mcp::tools::registry::TripMcpServer;

const READ_TOOLS: [&str; 19] = [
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

const WRITE_TOOLS: [&str; 36] = [
    "create_trip",
    "update_trip",
    "set_trip_places",
    "delete_trip",
    "create_day",
    "update_day",
    "delete_day",
    "create_item",
    "update_item",
    "delete_item",
    "create_booking",
    "update_booking",
    "delete_booking",
    "create_place",
    "update_place",
    "delete_place",
    "create_category",
    "update_category",
    "delete_category",
    "create_packing_list",
    "rename_packing_list",
    "delete_packing_list",
    "add_packing_entry",
    "update_packing_entry",
    "delete_packing_entry",
    "create_checklist",
    "rename_checklist",
    "delete_checklist",
    "add_checklist_entry",
    "update_checklist_entry",
    "delete_checklist_entry",
    "share_trip",
    "unshare_trip",
    "invite_member",
    "accept_invitation",
    "decline_invitation",
];

const DESTRUCTIVE_TOOLS: [&str; 12] = [
    "delete_trip",
    "delete_day",
    "delete_item",
    "delete_booking",
    "delete_place",
    "delete_category",
    "delete_packing_list",
    "delete_packing_entry",
    "delete_checklist",
    "delete_checklist_entry",
    "unshare_trip",
    "decline_invitation",
];

fn args(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().expect("object arguments").clone()
}

fn config(api_url: &str, read_only: bool) -> Config {
    Config {
        mode: Mode::Stdio,
        api_url: api_url.to_string(),
        auth: Auth::ApiToken(SecretString::from("synthetic-token")),
        read_only,
        log_filter: "trip_mcp=warn".to_string(),
        warnings: Vec::new(),
    }
}

async fn connect(
    server: TripMcpServer,
) -> (
    rmcp::service::RunningService<RoleClient, ()>,
    tokio::task::JoinHandle<rmcp::service::QuitReason>,
) {
    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
    let server_task = tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server initialize");
        running.waiting().await.expect("server wait")
    });
    let client = ().serve(client_io).await.expect("client initialize");
    (client, server_task)
}

async fn connect_mock<F>(
    handler: F,
) -> (
    rmcp::service::RunningService<RoleClient, ()>,
    tokio::task::JoinHandle<rmcp::service::QuitReason>,
    MockServer,
)
where
    F: Fn(&RecordedRequest, usize) -> MockReply + Send + Sync + 'static,
{
    let mock = MockServer::start(handler).await;
    let server = TripMcpServer::from_config(&config(&mock.base_url(), false)).expect("server");
    let (client, task) = connect(server).await;
    (client, task, mock)
}

async fn call(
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
        .unwrap()
        .to_string()
}

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture file")).unwrap()
}

fn collect_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => {
            for item in items {
                collect_strings(item, out);
            }
        }
        Value::Object(map) => {
            for value in map.values() {
                collect_strings(value, out);
            }
        }
        _ => {}
    }
}

#[tokio::test]
async fn full_and_read_only_tool_surfaces_annotations_and_no_quirk_leaks() {
    let mock = MockServer::start(|_, _| MockReply::json(200, json!([]))).await;

    // default mode: all 19 read + 36 write tools.
    let server = TripMcpServer::from_config(&config(&mock.base_url(), false)).unwrap();
    let (client, task) = connect(server).await;
    let tools = client.list_tools(None).await.unwrap().tools;
    let by_name: BTreeMap<&str, &rmcp::model::Tool> = tools
        .iter()
        .map(|tool| (tool.name.as_ref(), tool))
        .collect();
    let expected: BTreeSet<&str> = READ_TOOLS
        .iter()
        .chain(WRITE_TOOLS.iter())
        .copied()
        .collect();
    let actual: BTreeSet<&str> = by_name.keys().copied().collect();
    assert_eq!(actual, expected);
    assert_eq!(tools.len(), 55);
    assert!(!by_name.contains_key("placeholder"));

    for tool in &tools {
        assert!(
            tool.description
                .as_deref()
                .is_some_and(|d| !d.trim().is_empty()),
            "missing description for {}",
            tool.name
        );
        assert_eq!(
            tool.input_schema.get("type").and_then(Value::as_str),
            Some("object"),
            "non-object schema for {}",
            tool.name
        );
        assert_eq!(
            tool.input_schema.get("additionalProperties"),
            Some(&json!(false)),
            "additionalProperties must be false for {}",
            tool.name
        );
        let is_read = READ_TOOLS.contains(&tool.name.as_ref());
        let annotations = tool.annotations.as_ref().expect("annotations");
        assert_eq!(annotations.read_only_hint, Some(is_read), "{}", tool.name);
        assert_eq!(
            annotations.destructive_hint,
            Some(DESTRUCTIVE_TOOLS.contains(&tool.name.as_ref())),
            "{}",
            tool.name
        );
        assert_eq!(
            annotations.open_world_hint,
            Some(matches!(
                tool.name.as_ref(),
                "search_places" | "resolve_places"
            )),
            "{}",
            tool.name
        );
        // property names must not leak backend-only fields/abbreviations.
        let property_names: Vec<String> = tool
            .input_schema
            .get("properties")
            .and_then(Value::as_object)
            .expect("properties")
            .keys()
            .cloned()
            .collect();
        for forbidden_property in [
            "trip",
            "dt",
            "stored_filename",
            "uploaded_by",
            "ics_token",
            "cover_index",
            "image",
            "images",
        ] {
            assert!(
                !property_names.iter().any(|p| p == forbidden_property),
                "{} leaks input property {forbidden_property}",
                tool.name
            );
        }
        // descriptions/schema text must not expose backend quirks.
        let mut all_strings: Vec<String> = vec![tool
            .description
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default()];
        collect_strings(
            &Value::Object(tool.input_schema.as_ref().clone()),
            &mut all_strings,
        );
        for text in all_strings {
            let lower = text.to_lowercase();
            for forbidden in [
                "backend",
                "hidden required",
                "model_dump",
                "422",
                "route without",
                "stored_filename",
                "uploaded_by",
                "ics_token",
                "cover_index",
            ] {
                assert!(
                    !lower.contains(forbidden),
                    "{} leaks {forbidden:?} in text: {text}",
                    tool.name
                );
            }
        }
    }
    for name in DESTRUCTIVE_TOOLS {
        let annotations = by_name[name].annotations.as_ref().unwrap();
        assert_eq!(annotations.read_only_hint, Some(false), "{name}");
        assert_eq!(annotations.destructive_hint, Some(true), "{name}");
    }
    // titled link input schema accepts strings or {url,title} objects.
    let links_schema = by_name["create_item"]
        .input_schema
        .get("properties")
        .unwrap()
        .get("links")
        .unwrap()
        .to_string();
    assert!(links_schema.contains("string"));
    assert!(links_schema.contains("title"));
    let links_place_schema = by_name["update_place"]
        .input_schema
        .get("properties")
        .unwrap()
        .get("links")
        .unwrap()
        .to_string();
    assert!(links_place_schema.contains("url"));
    assert!(links_place_schema.contains("title"));

    // direct calls to write tools work only as configured; here we just verify
    // the server exposes them (backend mock returns []/404 for touched routes).
    assert_eq!(
        by_name["create_trip"].input_schema.get("required"),
        Some(&json!(["name"]))
    );
    assert_eq!(
        by_name["update_trip"].input_schema.get("required"),
        Some(&json!(["trip_id"]))
    );
    assert_eq!(
        by_name["delete_place"].input_schema.get("required"),
        Some(&json!(["place_id"]))
    );

    client.cancel().await.unwrap();
    let _ = task.await;

    // read-only mode: exactly 19 read tools, no writes.
    let readonly_server = TripMcpServer::from_config(&config(&mock.base_url(), true)).unwrap();
    let (readonly, readonly_task) = connect(readonly_server).await;
    let readonly_tools = readonly.list_tools(None).await.unwrap().tools;
    let readonly_names: BTreeSet<&str> = readonly_tools
        .iter()
        .map(|tool| tool.name.as_ref())
        .collect();
    assert_eq!(
        readonly_names,
        READ_TOOLS.iter().copied().collect::<BTreeSet<_>>()
    );
    for name in WRITE_TOOLS {
        let result = readonly.call_tool(CallToolRequestParams::new(name)).await;
        match result {
            Err(ServiceError::McpError(err)) => {
                assert_eq!(err.code, ErrorCode::INVALID_PARAMS, "{name}");
                assert!(
                    err.message.to_lowercase().contains("tool not found"),
                    "{name}"
                );
            }
            other => panic!("{name} should be unknown in read-only mode, got {other:?}"),
        }
    }
    readonly.cancel().await.unwrap();
    let _ = readonly_task.await;
}

#[tokio::test]
async fn read_only_stdio_process_hides_writes_and_rejects_direct_calls() {
    let trip_list: Value = serde_json::from_str(include_str!("fixtures/trip_list.json")).unwrap();
    let mock = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/trips" => MockReply::json(200, trip_list.clone()),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;
    let transport = TokioChildProcess::new(
        tokio::process::Command::new(env!("CARGO_BIN_EXE_trip-mcp")).configure(|cmd| {
            cmd.arg("stdio")
                .arg("--read-only")
                .arg("--api-url")
                .arg(mock.base_url())
                .arg("--api-token")
                .arg("synthetic-token")
                .env("RUST_LOG", "error");
        }),
    )
    .expect("spawn trip-mcp stdio --read-only");
    let client = ().serve(transport).await.expect("initialize read-only stdio");
    let tools = client.list_tools(None).await.unwrap().tools;
    let names: BTreeSet<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    assert_eq!(names, READ_TOOLS.iter().copied().collect::<BTreeSet<_>>());
    assert!(!names.contains("create_trip"));
    assert!(names.contains("search_places"));
    assert!(names.contains("resolve_places"));

    for write_tool in [
        "create_trip",
        "delete_place",
        "share_trip",
        "add_packing_entry",
    ] {
        let result = client
            .call_tool(CallToolRequestParams::new(write_tool))
            .await;
        match result {
            Err(ServiceError::McpError(err)) => {
                assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
                assert!(err.message.to_lowercase().contains("tool not found"));
            }
            other => panic!("{write_tool} unexpectedly callable in read-only mode: {other:?}"),
        }
    }

    let readable = structured(
        client
            .call_tool(
                CallToolRequestParams::new("list_trips")
                    .with_arguments(args(json!({"name_contains": "Spring"}))),
            )
            .await
            .unwrap(),
    );
    assert_eq!(readable["total"], json!(1));

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn titled_link_round_trip_negative_and_archived_errors_over_mcp() {
    let places_fixture = fixture("places.json");
    let detail_place = places_fixture["detail_with_gpx"].clone();
    let trip_detail = fixture("trip_detail.json");
    let item_source = trip_detail["days"][0]["items"][0].clone();

    let (client, task, mock) = connect_mock(move |req, _| {
        let body = if req.body.is_empty() {
            json!({})
        } else {
            req.json_body()
        };
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/places") => {
                let mut place = detail_place.clone();
                place["name"] = body["name"].clone();
                if let Some(links) = body.get("links") {
                    place["links"] = links.clone();
                }
                MockReply::json(200, place)
            }
            ("PUT", "/api/places/401") => {
                let mut place = detail_place.clone();
                if let Some(links) = body.get("links") {
                    place["links"] = links.clone();
                }
                MockReply::json(200, place)
            }
            ("DELETE", "/api/places/401") => MockReply::text(403, r#"{"detail":"Forbidden"}"#),
            ("POST", "/api/trips/101/days/201/items") => {
                let mut item = item_source.clone();
                item["text"] = body["text"].clone();
                if let Some(links) = body.get("links") {
                    item["links"] = links.clone();
                }
                item["day_id"] = json!(201);
                MockReply::json(200, item)
            }
            ("PUT", "/api/trips/101/days/201/items/301") => {
                let mut item = item_source.clone();
                if let Some(links) = body.get("links") {
                    item["links"] = links.clone();
                }
                item["day_id"] = json!(201);
                MockReply::json(200, item)
            }
            ("POST", "/api/trips/101/days") => MockReply::text(400, r#"{"detail":"Bad request"}"#),
            ("PUT", "/api/trips/101") => MockReply::text(400, r#"{"detail":"Bad request"}"#),
            _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
        }
    })
    .await;

    // titled-link round trip (PR #329) through MCP payloads: create -> update ->
    // duplicate by feeding output links back as input.
    let created_place = structured(
        call(
            &client,
            "create_place",
            json!({
                "name": "Synthetic Museum",
                "lat": 35.0,
                "lng": 135.0,
                "place": "Example City",
                "category_id": 501,
                "links": [{"url": "https://example.invalid/pr329", "title": "PR329 Create"}]
            }),
        )
        .await,
    );
    assert_eq!(created_place["links"][0]["title"], json!("PR329 Create"));
    let updated_place = structured(
        call(
            &client,
            "update_place",
            json!({
                "place_id": created_place["id"],
                "links": [{"url": "https://example.invalid/pr329", "title": "PR329 Update"}]
            }),
        )
        .await,
    );
    assert_eq!(updated_place["links"][0]["title"], json!("PR329 Update"));
    let duplicate_place = structured(
        call(
            &client,
            "create_place",
            json!({
                "name": "Synthetic Museum Duplicate",
                "lat": 35.0,
                "lng": 135.0,
                "place": "Example City",
                "category_id": 501,
                "links": updated_place["links"]
            }),
        )
        .await,
    );
    assert_eq!(duplicate_place["links"][0]["title"], json!("PR329 Update"));

    let created_item = structured(
        call(
            &client,
            "create_item",
            json!({
                "trip_id": 101,
                "day_id": 201,
                "text": "Synthetic item",
                "links": [{"url": "https://example.invalid/item", "title": "Item Create"}]
            }),
        )
        .await,
    );
    assert_eq!(created_item["links"][0]["title"], json!("Item Create"));
    let updated_item = structured(
        call(
            &client,
            "update_item",
            json!({
                "trip_id": 101,
                "day_id": 201,
                "item_id": created_item["id"],
                "links": [{"url": "https://example.invalid/item", "title": "Item Update"}]
            }),
        )
        .await,
    );
    assert_eq!(updated_item["links"][0]["title"], json!("Item Update"));
    let duplicate_item = structured(
        call(
            &client,
            "create_item",
            json!({
                "trip_id": 101,
                "day_id": 201,
                "text": "Synthetic item duplicate",
                "links": updated_item["links"]
            }),
        )
        .await,
    );
    assert_eq!(duplicate_item["links"][0]["title"], json!("Item Update"));

    let requests = mock.requests();
    let titled_payloads = requests
        .iter()
        .filter(|r| r.path == "/api/places" || r.path == "/api/trips/101/days/201/items")
        .filter(|r| r.method == "POST")
        .count();
    assert_eq!(titled_payloads, 4);
    for request in &requests {
        if let Some(links) = request.json_body().get("links").and_then(Value::as_array) {
            for link in links {
                assert_eq!(link["url"], json!(link["url"].as_str().unwrap()));
                assert!(link["title"].is_string(), "titled link missing title");
            }
        }
    }

    // permission/archived/negative failures are real structured tool errors.
    let forbidden = call(&client, "delete_place", json!({"place_id": 401})).await;
    assert_eq!(error_code(forbidden), "forbidden");
    let before = mock.request_count();
    let rejected_extra = call(
        &client,
        "delete_place",
        json!({"place_id": 401, "confirm": true}),
    )
    .await;
    assert_eq!(rejected_extra.is_error, Some(true));
    assert_eq!(
        mock.request_count(),
        before,
        "confirm flag must not be accepted"
    );
    let archived_day = call(
        &client,
        "create_day",
        json!({"trip_id": 101, "label": "Archived day"}),
    )
    .await;
    assert_eq!(error_code(archived_day), "bad_request");
    let archived_trip = call(
        &client,
        "update_trip",
        json!({"trip_id": 101, "notes": "Blocked archived update"}),
    )
    .await;
    assert_eq!(error_code(archived_trip), "bad_request");
    assert_eq!(
        mock.request_count(),
        before + 2,
        "mutations must not be retried"
    );

    client.cancel().await.unwrap();
    let _ = task.await;
}
