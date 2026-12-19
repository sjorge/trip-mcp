mod common;

use rmcp::model::CallToolRequestParams;
use rmcp::{RoleClient, ServiceExt};
use secrecy::SecretString;
use serde_json::{json, Value};

use common::mock_http::{MockReply, MockServer};
use trip_mcp::config::{Auth, Config, Mode};
use trip_mcp::tools::registry::TripMcpServer;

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

async fn connect_client(
    config: &Config,
) -> (
    rmcp::service::RunningService<RoleClient, ()>,
    tokio::task::JoinHandle<rmcp::service::QuitReason>,
) {
    let (server_io, client_io) = tokio::io::duplex(32 * 1024);
    let server = TripMcpServer::from_config(config).expect("build server");
    let server_task = tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server initialize");
        running.waiting().await.expect("server wait")
    });
    let client = ().serve(client_io).await.expect("client initialize");
    (client, server_task)
}

#[tokio::test]
async fn list_and_get_trip_vertical_slice_over_mcp_with_mock_trip_api() {
    let trip_list_fixture: Value =
        serde_json::from_str(include_str!("../test/fixtures/trip_list.json")).unwrap();
    let trip_detail_fixture: Value =
        serde_json::from_str(include_str!("../test/fixtures/trip_detail.json")).unwrap();
    let trips_list_response = trip_list_fixture.clone();
    let trip_detail_response = trip_detail_fixture.clone();
    let mock = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/trips" => MockReply::json(200, trips_list_response.clone()),
        "/api/trips/101" => MockReply::json(200, trip_detail_response.clone()),
        "/api/trips/999" => MockReply::text(404, r#"{"detail":"Not found"}"#),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let config = test_config(&mock.base_url());
    let (client, server_task) = connect_client(&config).await;

    let tools = client.list_tools(None).await.unwrap().tools;
    let list_tool = tools
        .iter()
        .find(|tool| tool.name == "list_trips")
        .expect("list_trips registered");
    let get_tool = tools
        .iter()
        .find(|tool| tool.name == "get_trip")
        .expect("get_trip registered");
    assert!(!tools.iter().any(|tool| tool.name == "placeholder"));
    for tool in [list_tool, get_tool] {
        let annotations = tool.annotations.as_ref().expect("annotations");
        assert_eq!(annotations.read_only_hint, Some(true));
        assert_eq!(annotations.destructive_hint, Some(false));
        assert_eq!(
            tool.input_schema.get("type").and_then(Value::as_str),
            Some("object")
        );
    }
    let list_props = list_tool
        .input_schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap();
    for field in [
        "name_contains",
        "include_archived",
        "currency",
        "ids",
        "id_min",
        "id_max",
        "offset",
        "limit",
    ] {
        assert!(list_props.contains_key(field), "missing {field}");
    }
    let get_props = get_tool
        .input_schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap();
    assert!(get_props.contains_key("trip_id"));
    assert_eq!(
        get_tool.input_schema.get("required"),
        Some(&json!(["trip_id"]))
    );

    // list_trips: default archived=false, name filter, compact fields only
    let list_result = client
        .call_tool(
            CallToolRequestParams::new("list_trips")
                .with_arguments(args(json!({"name_contains": "spring"}))),
        )
        .await
        .unwrap();
    assert_eq!(list_result.is_error, Some(false));
    let listed = list_result.structured_content.unwrap();
    assert_eq!(listed["total"], json!(1));
    assert_eq!(listed["offset"], json!(0));
    assert_eq!(listed["limit"], json!(20));
    assert_eq!(listed["has_more"], json!(false));
    assert_eq!(
        listed["items"],
        json!([{
            "id": 101,
            "name": "Synthetic Spring Trip",
            "currency": "EUR",
            "archived": false,
            "day_count": 2,
            "collaborator_count": 1
        }])
    );
    let listed_text = listed.to_string();
    assert!(!listed_text.contains("Synthetic trip notes"));
    assert!(!listed_text.contains("Synthetic day notes"));

    // Archived trips are included by default; paging after sorting puts
    // non-archived trips before archived ones.
    let archived_page = client
        .call_tool(
            CallToolRequestParams::new("list_trips").with_arguments(args(json!({
                "offset": 1,
                "limit": 1
            }))),
        )
        .await
        .unwrap()
        .structured_content
        .unwrap();
    assert_eq!(archived_page["total"], json!(2));
    assert_eq!(archived_page["has_more"], json!(false));
    assert_eq!(archived_page["items"][0]["id"], json!(102));
    assert_eq!(archived_page["items"][0]["archived"], json!(true));

    let active_only = client
        .call_tool(
            CallToolRequestParams::new("list_trips")
                .with_arguments(args(json!({"include_archived": false}))),
        )
        .await
        .unwrap()
        .structured_content
        .unwrap();
    assert_eq!(active_only["total"], json!(1));
    assert_eq!(active_only["items"][0]["id"], json!(101));

    // get_trip: compact overview, no detail leaks or share URL
    let detail_result = client
        .call_tool(
            CallToolRequestParams::new("get_trip").with_arguments(args(json!({"trip_id": 101}))),
        )
        .await
        .unwrap();
    assert_eq!(detail_result.is_error, Some(false));
    let detail = detail_result.structured_content.unwrap();
    assert_eq!(detail["id"], json!(101));
    assert_eq!(detail["currency"], json!("EUR"));
    assert_eq!(detail["shared"], json!(false));
    assert_eq!(
        detail["places"],
        json!([
            {"id": 401, "name": "Synthetic Museum"},
            {"id": 402, "name": "Synthetic Park"}
        ])
    );
    assert_eq!(detail["days"][0]["item_count"], json!(1));
    assert_eq!(detail["days"][0]["booking_count"], json!(1));
    let detail_text = detail.to_string();
    for forbidden in [
        "Synthetic museum visit",
        "Synthetic Hotel Booking",
        "Synthetic place description",
        "CONF-EXAMPLE-001",
        "/s/t/",
        "packing",
        "checklist",
    ] {
        assert!(
            !detail_text.contains(forbidden),
            "get_trip leaked {forbidden:?}: {detail_text}"
        );
    }

    // backend 404 preserved as structured tool error
    let not_found = client
        .call_tool(
            CallToolRequestParams::new("get_trip").with_arguments(args(json!({"trip_id": 999}))),
        )
        .await
        .unwrap();
    assert_eq!(not_found.is_error, Some(true));
    let err = not_found.structured_content.unwrap();
    assert_eq!(err["error"]["code"], json!("not_found"));
    assert!(err["error"]["message"].as_str().unwrap().contains("404"));

    // validation errors happen before any backend call
    let calls_before = mock.request_count();
    for bad in [
        json!({"id_min": 10, "id_max": 5}),
        json!({"limit": 101}),
        json!({"offset": "nope"}),
    ] {
        let result = client
            .call_tool(CallToolRequestParams::new("list_trips").with_arguments(args(bad)))
            .await
            .unwrap();
        assert_eq!(result.is_error, Some(true));
        assert!(!result.content.is_empty());
    }
    let invalid_range = client
        .call_tool(
            CallToolRequestParams::new("list_trips")
                .with_arguments(args(json!({"id_min": 10, "id_max": 5}))),
        )
        .await
        .unwrap();
    assert_eq!(invalid_range.is_error, Some(true));
    assert_eq!(
        invalid_range.structured_content.unwrap()["error"]["code"],
        json!("invalid_input")
    );
    let limit_exceeded = client
        .call_tool(
            CallToolRequestParams::new("list_trips").with_arguments(args(json!({"limit": 101}))),
        )
        .await
        .unwrap();
    assert_eq!(limit_exceeded.is_error, Some(true));
    assert_eq!(
        limit_exceeded.structured_content.unwrap()["error"]["code"],
        json!("invalid_input")
    );
    assert_eq!(
        mock.request_count(),
        calls_before,
        "invalid range/limit must not call backend"
    );

    let requests = mock.requests();
    assert!(requests.len() >= 4);
    for request in &requests {
        assert_eq!(
            request.headers.get("x-api-token").map(String::as_str),
            Some("synthetic-token"),
            "missing API token header on {} {}",
            request.method,
            request.path
        );
    }

    client.cancel().await.unwrap();
    let _ = server_task.await;
}
