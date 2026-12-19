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

async fn connect_with_mock<F>(
    handler: F,
) -> (
    rmcp::service::RunningService<RoleClient, ()>,
    tokio::task::JoinHandle<rmcp::service::QuitReason>,
    MockServer,
)
where
    F: Fn(&common::mock_http::RecordedRequest, usize) -> MockReply + Send + Sync + 'static,
{
    let mock = MockServer::start(handler).await;
    let config = test_config(&mock.base_url());
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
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

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture file")).unwrap()
}

fn trip_detail_with_extra_day() -> Value {
    let mut detail = fixture("trip_detail.json");
    detail["days"].as_array_mut().unwrap().push(json!({
        "id": 202,
        "label": "Osaka Castle Day",
        "dt": "2026-04-02",
        "notes": null,
        "items": [
            {
                "id": 302,
                "time": null,
                "text": "Synthetic lunch idea",
                "comment": null,
                "lat": null,
                "lng": null,
                "price": null,
                "status": "optional",
                "gpx": null,
                "links": null,
                "place": null,
                "day_id": 202,
                "image": null,
                "image_id": null,
                "images": [],
                "paid_by": null,
                "attachments": []
            },
            {
                "id": 303,
                "time": "10:00",
                "text": "Synthetic temple walk",
                "comment": "Bring water",
                "lat": null,
                "lng": null,
                "price": 5.0,
                "status": "pending",
                "gpx": null,
                "links": null,
                "place": {
                    "id": 402,
                    "name": "Synthetic Park",
                    "description": "Synthetic place description that list_trip_items must not return"
                },
                "day_id": 202,
                "image": null,
                "image_id": null,
                "images": [],
                "paid_by": "friend",
                "attachments": []
            }
        ],
        "bookings": [
            {
                "id": 602,
                "type": "train",
                "label": "Synthetic Train",
                "reference": null,
                "notes": null,
                "day_id": 202,
                "attachments": []
            },
            {
                "id": 603,
                "type": "flight",
                "label": "Synthetic Flight",
                "reference": "FLT-1",
                "notes": "Window seat",
                "day_id": 202,
                "attachments": []
            },
            {
                "id": 604,
                "type": "hotel",
                "label": "Synthetic Hotel Booking",
                "reference": "CONF-EXAMPLE-001",
                "notes": "Synthetic booking notes",
                "day_id": 202,
                "attachments": [
                    {
                        "id": 701,
                        "filename": "example-confirmation.pdf",
                        "file_size": 1234,
                        "stored_filename": "example-stored.pdf",
                        "uploaded_by": "owner"
                    }
                ]
            }
        ]
    }));
    detail
}

#[tokio::test]
async fn days_bookings_items_over_mcp_with_mock_api() {
    let detail = trip_detail_with_extra_day();
    let (client, server_task, mock) = connect_with_mock(move |req, _| match req.path.as_str() {
        "/api/trips/101" => MockReply::json(200, detail.clone()),
        "/api/trips/999" => MockReply::text(404, r#"{"detail":"Not found"}"#),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    // get_trip_days requires a selector and validates before backend calls.
    let no_selector = call(&client, "get_trip_days", json!({"trip_id": 101})).await;
    assert_eq!(no_selector.is_error, Some(true));
    assert_eq!(
        no_selector.structured_content.unwrap()["error"]["code"],
        json!("invalid_input")
    );
    assert_eq!(mock.request_count(), 0);

    let by_name = structured(
        call(
            &client,
            "get_trip_days",
            json!({"trip_id": 101, "name_contains": "osaka"}),
        )
        .await,
    );
    assert_eq!(by_name["total"], json!(1));
    let day = &by_name["items"][0];
    assert_eq!(day["id"], json!(202));
    assert_eq!(day["label"], json!("Osaka Castle Day"));
    assert_eq!(day["items"].as_array().unwrap().len(), 2);
    assert_eq!(day["bookings"].as_array().unwrap().len(), 3);
    let place = &day["items"][1]["place"];
    assert_eq!(place, &json!({"id": 402, "name": "Synthetic Park"}));
    assert!(!by_name
        .to_string()
        .contains("list_trip_items must not return"));

    let by_ids = structured(
        call(
            &client,
            "get_trip_days",
            json!({"trip_id": 101, "day_ids": [202]}),
        )
        .await,
    );
    assert_eq!(by_ids, by_name);

    let day_one = structured(
        call(
            &client,
            "get_trip_days",
            json!({"trip_id": 101, "day_id_min": 201, "day_id_max": 201}),
        )
        .await,
    );
    assert_eq!(day_one["total"], json!(1));
    assert_eq!(day_one["items"][0]["id"], json!(201));
    assert_eq!(
        day_one["items"][0]["bookings"][0]["attachments"][0]["filename"],
        json!("example-confirmation.pdf")
    );
    assert!(day_one["items"][0]["bookings"][0]["attachments"][0]
        .get("stored_filename")
        .is_none());
    let day_place = &day_one["items"][0]["items"][0]["place"];
    let place_keys: Vec<&str> = day_place
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(place_keys.len(), 2);
    assert!(!day_one.to_string().contains("Synthetic place description"));

    let over_limit = call(
        &client,
        "get_trip_days",
        json!({"trip_id": 101, "name_contains": "Day", "limit": 26}),
    )
    .await;
    assert_eq!(over_limit.is_error, Some(true));

    // list_bookings aggregates by default.
    let bookings = structured(
        call(
            &client,
            "list_bookings",
            json!({"trip_id": 101, "types": ["flight", "hotel"]}),
        )
        .await,
    );
    assert_eq!(bookings["total"], json!(2));
    let hotel = bookings["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["type"] == json!("hotel"))
        .expect("aggregated hotel");
    assert_eq!(
        hotel["rows"],
        json!([
            {"id": 601, "day_id": 201},
            {"id": 604, "day_id": 202}
        ])
    );
    let aggregated = structured(
        call(
            &client,
            "list_bookings",
            json!({"trip_id": 101, "types": ["flight", "hotel"], "aggregate": true}),
        )
        .await,
    );
    assert_eq!(aggregated, bookings);
    let raw_bookings = structured(
        call(
            &client,
            "list_bookings",
            json!({"trip_id": 101, "types": ["flight", "hotel"], "aggregate": false}),
        )
        .await,
    );
    assert_eq!(raw_bookings["total"], json!(3));
    assert_eq!(
        raw_bookings["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["rows"][0]["id"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![601, 603, 604]
    );
    assert!(raw_bookings["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|b| b["rows"].as_array().map(Vec::len) == Some(1)));
    let typed = structured(
        call(
            &client,
            "list_bookings",
            json!({"trip_id": 101, "day_ids": [202], "text_contains": "window"}),
        )
        .await,
    );
    assert_eq!(typed["total"], json!(1));
    assert_eq!(typed["items"][0]["rows"][0]["id"], json!(603));
    assert_eq!(typed["items"][0]["rows"][0]["day_id"], json!(202));
    assert!(typed["items"][0].get("id").is_none());
    assert!(typed["items"][0].get("day_id").is_none());

    // list_trip_items
    let items = structured(
        call(
            &client,
            "list_trip_items",
            json!({"trip_id": 101, "text_contains": "temple"}),
        )
        .await,
    );
    assert_eq!(items["total"], json!(1));
    assert_eq!(items["items"][0]["id"], json!(303));
    assert_eq!(items["items"][0]["day_label"], json!("Osaka Castle Day"));
    assert_eq!(
        items["items"][0]["place"],
        json!({"id": 402, "name": "Synthetic Park"})
    );
    assert!(!items
        .to_string()
        .contains("Synthetic place description that list_trip_items"));

    let by_place = structured(
        call(
            &client,
            "list_trip_items",
            json!({"trip_id": 101, "place_id": 402, "paid_by": "friend"}),
        )
        .await,
    );
    assert_eq!(by_place["total"], json!(1));
    assert_eq!(by_place["items"][0]["id"], json!(303));

    let by_status = structured(
        call(
            &client,
            "list_trip_items",
            json!({"trip_id": 101, "statuses": ["optional", "booked"]}),
        )
        .await,
    );
    assert_eq!(
        by_status["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![301, 302]
    );

    let not_found = call(&client, "list_bookings", json!({"trip_id": 999})).await;
    assert_eq!(not_found.is_error, Some(true));
    assert_eq!(
        not_found.structured_content.unwrap()["error"]["code"],
        json!("not_found")
    );

    for request in mock.requests() {
        assert_eq!(
            request.headers.get("x-api-token").map(String::as_str),
            Some("synthetic-token")
        );
    }

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn places_and_provider_tools_over_mcp_with_mock_api() {
    let places_fixture = fixture("places.json");
    let list_places_response = places_fixture["list"].clone();
    let detail_401_response = places_fixture["detail_with_gpx"].clone();
    let detail_403_response = places_fixture["list"][1].clone();
    let trip_detail = fixture("trip_detail.json");
    let providers_fixture = fixture("providers.json");
    let search_response = providers_fixture["search"].clone();
    let resolve_response = providers_fixture["resolve"].clone();

    let (client, server_task, mock) = connect_with_mock(move |req, _| match req.path.as_str() {
        "/api/places" => MockReply::json(200, list_places_response.clone()),
        "/api/places/401" => MockReply::json(200, detail_401_response.clone()),
        "/api/places/403" => MockReply::json(200, detail_403_response.clone()),
        "/api/trips/101" => MockReply::json(200, trip_detail.clone()),
        path if path.starts_with("/api/completions/search?q=") => {
            MockReply::json(200, search_response.clone())
        }
        "/api/completions/bulk" => MockReply::json(200, resolve_response.clone()),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let global = structured(call(&client, "list_places", json!({})).await);
    assert_eq!(global["total"], json!(2));
    let global_ids: Vec<i64> = global["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(global_ids, vec![403, 401]);
    assert!(!global.to_string().contains("Synthetic place description"));

    let scoped = structured(call(&client, "list_places", json!({"trip_id": 101})).await);
    assert_eq!(scoped["total"], json!(1));
    assert_eq!(scoped["items"][0]["id"], json!(401));
    let scoped_ids: Vec<i64> = scoped["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert!(scoped_ids.iter().all(|id| global_ids.contains(id)));

    let filtered = structured(
        call(
            &client,
            "list_places",
            json!({"name_contains": "cafe", "favorite": false, "category_ids": [502]}),
        )
        .await,
    );
    assert_eq!(filtered["total"], json!(1));
    assert_eq!(filtered["items"][0]["id"], json!(403));

    let detail = structured(call(&client, "get_places", json!({"place_ids": [401]})).await);
    let places = detail["places"].as_array().unwrap();
    assert_eq!(places.len(), 1);
    assert_eq!(places[0]["id"], json!(401));
    assert_eq!(
        places[0]["description"],
        json!("Synthetic place description.")
    );
    assert!(places[0].get("gpx").is_none());
    assert_eq!(places[0]["links"][0]["title"], json!("Example Place Info"));

    let detail_with_gpx = structured(
        call(
            &client,
            "get_places",
            json!({"place_ids": [401], "include_gpx": true}),
        )
        .await,
    );
    assert!(detail_with_gpx["places"][0]["gpx"]
        .as_str()
        .unwrap()
        .contains("<gpx"));

    let calls_before = mock.request_count();
    let too_many: Vec<i64> = (1..=201).collect();
    let too_many_result = call(&client, "get_places", json!({"place_ids": too_many})).await;
    assert_eq!(too_many_result.is_error, Some(true));
    assert_eq!(
        too_many_result.structured_content.unwrap()["error"]["code"],
        json!("invalid_input")
    );
    assert_eq!(mock.request_count(), calls_before);

    let search = structured(
        call(
            &client,
            "search_places",
            json!({"query": "  Synthetic Query "}),
        )
        .await,
    );
    assert_eq!(search["saved"], json!(false));
    assert_eq!(
        search["results"][0]["name"],
        json!("Synthetic Search Result")
    );

    let resolved = structured(
        call(
            &client,
            "resolve_places",
            json!({"queries": ["first query", "second query"]}),
        )
        .await,
    );
    assert_eq!(resolved["saved"], json!(false));
    assert_eq!(
        resolved["results"][0]["name"],
        json!("Synthetic Resolved Result")
    );

    let blank_query = call(&client, "search_places", json!({"query": "   "})).await;
    assert_eq!(blank_query.is_error, Some(true));

    let requests = mock.requests();
    let search_request = requests
        .iter()
        .find(|r| r.path.starts_with("/api/completions/search"))
        .expect("provider search request");
    assert_eq!(search_request.method, "GET");
    assert_eq!(
        search_request.path,
        "/api/completions/search?q=Synthetic+Query"
    );
    let resolve_request = requests
        .iter()
        .find(|r| r.path == "/api/completions/bulk")
        .expect("provider resolve request");
    assert_eq!(resolve_request.method, "POST");
    assert_eq!(
        resolve_request.json_body(),
        json!(["first query", "second query"])
    );
    assert!(!requests
        .iter()
        .any(|r| r.method == "POST" && r.path == "/api/places"));

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn provider_errors_are_actionable_and_never_write_to_trip() {
    let (client, server_task, mock) = connect_with_mock(|req, _| match req.path.as_str() {
        path if path.starts_with("/api/completions/search?q=") => {
            MockReply::text(400, r#"{"detail":"Google Maps API key not configured"}"#)
        }
        "/api/completions/bulk" => MockReply::text(
            400,
            r#"{"detail":"Google Maps links provided but missing API key"}"#,
        ),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let search_err = call(&client, "search_places", json!({"query": "somewhere"})).await;
    assert_eq!(search_err.is_error, Some(true));
    let search_err = search_err.structured_content.unwrap();
    assert_eq!(search_err["error"]["code"], json!("bad_request"));
    assert!(search_err["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Google Maps API key not configured"));

    let resolve_err = call(
        &client,
        "resolve_places",
        json!({"queries": ["https://maps.google.com/example"]}),
    )
    .await;
    assert_eq!(resolve_err.is_error, Some(true));
    let resolve_err = resolve_err.structured_content.unwrap();
    assert_eq!(resolve_err["error"]["code"], json!("bad_request"));
    assert!(resolve_err["error"]["message"]
        .as_str()
        .unwrap()
        .contains("missing API key"));

    let requests = mock.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "GET");
    assert!(requests[0].path.starts_with("/api/completions/search?q="));
    assert_eq!(requests[1].method, "POST");
    assert_eq!(requests[1].path, "/api/completions/bulk");
    assert!(!requests
        .iter()
        .any(|r| r.path == "/api/places" || r.path.starts_with("/api/trips")));

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn categories_balance_share_invitations_over_mcp_with_mock_api() {
    let categories = fixture("categories.json");
    let social = fixture("social.json");
    let balance = social["balance"].clone();
    let share = social["share_details"].clone();
    let invitations = social["pending_invitations"].clone();

    let (client, server_task, _mock) = connect_with_mock(move |req, _| match req.path.as_str() {
        "/api/categories" => MockReply::json(200, categories.clone()),
        "/api/trips/101/balance" => MockReply::json(200, balance.clone()),
        "/api/trips/101/share" => MockReply::json(200, share.clone()),
        "/api/trips/103/balance" => MockReply::text(500, r#"{"detail":"Balance failed"}"#),
        "/api/trips/103/share" => MockReply::text(500, r#"{"detail":"Share lookup failed"}"#),
        "/api/trips/invitations" => MockReply::json(200, invitations.clone()),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let categories = structured(call(&client, "list_categories", json!({})).await);
    assert_eq!(categories["total"], json!(2));
    assert_eq!(categories["items"][0]["name"], json!("Synthetic Culture"));
    let categories_text = categories.to_string();
    assert!(!categories_text.contains("favicon"));

    let balance_ok = structured(call(&client, "get_trip_balance", json!({"trip_id": 101})).await);
    assert_eq!(balance_ok["available"], json!(true));
    assert!(balance_ok.get("reason").is_none());
    assert_eq!(balance_ok["entries"].as_array().unwrap().len(), 2);
    let entries_text = balance_ok["entries"].to_string();
    assert!(entries_text.contains("friend") || entries_text.contains("owner"));

    let balance_missing =
        structured(call(&client, "get_trip_balance", json!({"trip_id": 102})).await);
    assert_eq!(balance_missing["available"], json!(false));
    assert_eq!(
        balance_missing["reason"],
        json!("not available for this trip")
    );
    assert_eq!(balance_missing["entries"], json!([]));

    let share_ok = structured(call(&client, "get_trip_share", json!({"trip_id": 101})).await);
    assert_eq!(share_ok["shared"], json!(true));
    assert_eq!(share_ok["url"], json!("/s/t/synthetic-share-token"));
    assert_eq!(share_ok["is_full_access"], json!(false));

    let share_missing = structured(call(&client, "get_trip_share", json!({"trip_id": 102})).await);
    assert_eq!(share_missing["shared"], json!(false));
    assert_eq!(share_missing["url"], Value::Null);
    assert_eq!(share_missing["is_full_access"], Value::Null);

    // failed requests remain distinguishable from explicit unavailable/not-shared results.
    let balance_failed = call(&client, "get_trip_balance", json!({"trip_id": 103})).await;
    assert_eq!(balance_failed.is_error, Some(true));
    assert_eq!(
        balance_failed.structured_content.unwrap()["error"]["code"],
        json!("trip_api_error")
    );
    let share_failed = call(&client, "get_trip_share", json!({"trip_id": 103})).await;
    assert_eq!(share_failed.is_error, Some(true));
    assert_eq!(
        share_failed.structured_content.unwrap()["error"]["code"],
        json!("trip_api_error")
    );

    let invitations = structured(call(&client, "list_pending_invitations", json!({})).await);
    assert_eq!(invitations["total"], json!(1));
    assert_eq!(invitations["items"][0]["id"], json!(102));
    assert_eq!(invitations["items"][0]["invited_by"], json!("owner"));
    assert!(!invitations.to_string().contains("notes"));

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn packing_and_checklists_default_and_named_over_mcp_with_mock_api() {
    let packing = fixture("packing.json");
    let checklists = fixture("checklists.json");
    let default_packing = packing["default_entries"].clone();
    let named_packing = packing["named_lists"].clone();
    let default_checklists = checklists["default_entries"].clone();
    let named_checklists = checklists["named_lists"].clone();

    let (client, server_task, mock) = connect_with_mock(move |req, _| match req.path.as_str() {
        "/api/trips/101/packing" => MockReply::json(200, default_packing.clone()),
        "/api/trips/101/packing-lists" => MockReply::json(200, named_packing.clone()),
        "/api/trips/101/checklist" => MockReply::json(200, default_checklists.clone()),
        "/api/trips/101/checklists" => MockReply::json(200, named_checklists.clone()),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let packing_meta =
        structured(call(&client, "list_packing_lists", json!({"trip_id": 101})).await);
    assert_eq!(packing_meta["total"], json!(3));
    assert_eq!(packing_meta["items"][0]["id"], Value::Null);
    assert_eq!(packing_meta["items"][0]["is_default"], json!(true));
    assert_eq!(packing_meta["items"][0]["entry_count"], json!(2));
    let meta_text = packing_meta.to_string();
    assert!(!meta_text.contains("Synthetic rain jacket"));
    assert!(!meta_text.contains("Synthetic flashlight"));

    let default_entries =
        structured(call(&client, "get_packing_list", json!({"trip_id": 101})).await);
    assert_eq!(default_entries["total"], json!(2));
    assert_eq!(default_entries["items"][0]["id"], json!(801));
    assert_eq!(default_entries["items"][0]["qt"], json!(1));

    let named_entries = structured(
        call(
            &client,
            "get_packing_list",
            json!({"trip_id": 101, "list_id": 811}),
        )
        .await,
    );
    assert_eq!(named_entries["total"], json!(1));
    assert_eq!(
        named_entries["items"][0]["text"],
        json!("Synthetic flashlight")
    );

    let empty_named = structured(
        call(
            &client,
            "get_packing_list",
            json!({"trip_id": 101, "list_id": 812}),
        )
        .await,
    );
    assert_eq!(empty_named["total"], json!(0));
    assert_eq!(empty_named["items"], json!([]));

    let missing_named = call(
        &client,
        "get_packing_list",
        json!({"trip_id": 101, "list_id": 999}),
    )
    .await;
    assert_eq!(missing_named.is_error, Some(true));
    assert_eq!(
        missing_named.structured_content.unwrap()["error"]["code"],
        json!("not_found")
    );

    let only_unpacked = structured(
        call(
            &client,
            "get_packing_list",
            json!({"trip_id": 101, "only_unpacked": true}),
        )
        .await,
    );
    assert_eq!(only_unpacked["total"], json!(1));
    assert_eq!(only_unpacked["items"][0]["id"], json!(801));

    let checklist_meta =
        structured(call(&client, "list_checklists", json!({"trip_id": 101})).await);
    assert_eq!(checklist_meta["total"], json!(3));
    assert_eq!(checklist_meta["items"][0]["id"], Value::Null);
    assert!(!checklist_meta
        .to_string()
        .contains("Synthetic passport check"));

    let check_default = structured(call(&client, "get_checklist", json!({"trip_id": 101})).await);
    assert_eq!(check_default["total"], json!(2));
    assert_eq!(
        check_default["items"][1]["notify_dt"],
        json!("2026-03-30T09:00:00")
    );

    let check_named = structured(
        call(
            &client,
            "get_checklist",
            json!({"trip_id": 101, "list_id": 841}),
        )
        .await,
    );
    assert_eq!(check_named["total"], json!(1));
    assert_eq!(
        check_named["items"][0]["text"],
        json!("Synthetic water plants")
    );

    let only_unchecked = structured(
        call(
            &client,
            "get_checklist",
            json!({"trip_id": 101, "only_unchecked": true}),
        )
        .await,
    );
    assert_eq!(only_unchecked["total"], json!(1));
    assert_eq!(only_unchecked["items"][0]["id"], json!(832));

    let missing_checklist = call(
        &client,
        "get_checklist",
        json!({"trip_id": 101, "list_id": 999}),
    )
    .await;
    assert_eq!(missing_checklist.is_error, Some(true));
    assert_eq!(
        missing_checklist.structured_content.unwrap()["error"]["code"],
        json!("not_found")
    );

    let requests = mock.requests();
    let paths: Vec<&str> = requests.iter().map(|r| r.path.as_str()).collect();
    assert!(paths.contains(&"/api/trips/101/packing"));
    assert!(paths.contains(&"/api/trips/101/packing-lists"));
    assert!(paths.contains(&"/api/trips/101/checklist"));
    assert!(paths.contains(&"/api/trips/101/checklists"));

    client.cancel().await.unwrap();
    let _ = server_task.await;
}
