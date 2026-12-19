mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use rmcp::model::CallToolRequestParams;
use rmcp::{RoleClient, ServiceExt};
use secrecy::SecretString;
use serde_json::{json, Value};

use common::mock_http::{MockReply, MockServer};
use trip_mcp::config::{Auth, Config, Mode};
use trip_mcp::tools::registry::TripMcpServer;

const READ_TOOL_NAMES: [&str; 19] = [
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

fn scenario_trip_list() -> Value {
    json!([
        {
            "id": 901,
            "name": "2026: Synthetic Japan - Osaka & Kansai",
            "archived": false,
            "currency": "JPY",
            "notes": null,
            "archival_review": null,
            "image": null,
            "image_id": null,
            "days": 2,
            "collaborators": [
                {"user": "owner", "invited_by": null, "invited_at": null, "joined_at": null}
            ]
        },
        {
            "id": 902,
            "name": "2025: Synthetic Archived Japan",
            "archived": true,
            "currency": "JPY",
            "notes": "Synthetic archived notes",
            "archival_review": null,
            "image": null,
            "image_id": null,
            "days": 1,
            "collaborators": []
        },
        {
            "id": 903,
            "name": "Synthetic Other Trip",
            "archived": false,
            "currency": "EUR",
            "notes": null,
            "archival_review": null,
            "image": null,
            "image_id": null,
            "days": 0,
            "collaborators": []
        }
    ])
}

fn scenario_place_full(
    id: i64,
    name: &str,
    place: &str,
    description: &str,
    lat: f64,
    lng: f64,
    gpx: Option<&str>,
) -> Value {
    json!({
        "id": id,
        "user": "owner",
        "name": name,
        "lat": lat,
        "lng": lng,
        "place": place,
        "category": {
            "id": 501,
            "name": "Synthetic Culture",
            "color": "#112233",
            "image": "/favicon.png",
            "image_id": null
        },
        "allowdog": false,
        "description": description,
        "price": 10.0,
        "duration": 60,
        "visited": true,
        "image": null,
        "image_id": null,
        "favorite": true,
        "gpx": gpx,
        "restroom": true,
        "links": [{"url": "https://example.invalid/place", "title": "Example Place"}],
        "trip_count": if id == 953 { 0 } else { 1 }
    })
}

fn scenario_places_list() -> Value {
    json!([
        scenario_place_full(
            951,
            "Osaka Synthetic Museum",
            "Osaka",
            "Synthetic Osaka place description.",
            34.69,
            135.50,
            Some("1")
        ),
        scenario_place_full(
            952,
            "Kyoto Synthetic Garden",
            "Kyoto",
            "Synthetic Kyoto place description.",
            35.01,
            135.76,
            None
        ),
        scenario_place_full(
            953,
            "Synthetic Extra Place",
            "Nara",
            "Synthetic extra place description.",
            34.69,
            135.80,
            None
        )
    ])
}

fn scenario_place_detail(id: i64) -> Value {
    match id {
        951 => scenario_place_full(
            951,
            "Osaka Synthetic Museum",
            "Osaka",
            "Synthetic Osaka place description.",
            34.69,
            135.50,
            Some("<gpx version=\"1.1\"><trk><name>synthetic-osaka</name></trk></gpx>"),
        ),
        952 => scenario_place_full(
            952,
            "Kyoto Synthetic Garden",
            "Kyoto",
            "Synthetic Kyoto place description.",
            35.01,
            135.76,
            None,
        ),
        _ => scenario_place_full(
            953,
            "Synthetic Extra Place",
            "Nara",
            "Synthetic extra place description.",
            34.69,
            135.80,
            None,
        ),
    }
}

fn scenario_trip_detail() -> Value {
    json!({
        "id": 901,
        "name": "2026: Synthetic Japan - Osaka & Kansai",
        "archived": false,
        "currency": "JPY",
        "notes": "Synthetic Japan trip notes for summary.",
        "archival_review": null,
        "image": null,
        "image_id": null,
        "shared": true,
        "collaborators": [
            {"user": "owner", "invited_by": null, "invited_at": null, "joined_at": null}
        ],
        "places": [
            scenario_place_full(951, "Osaka Synthetic Museum", "Osaka", "Synthetic Osaka place description.", 34.69, 135.50, Some("1")),
            scenario_place_full(952, "Kyoto Synthetic Garden", "Kyoto", "Synthetic Kyoto place description.", 35.01, 135.76, None)
        ],
        "attachments": [],
        "days": [
            {
                "id": 911,
                "label": "Osaka Arrival",
                "dt": "2026-04-01",
                "notes": "Synthetic Osaka day notes.",
                "items": [
                    {
                        "id": 921,
                        "time": "09:00",
                        "text": "Synthetic Osaka item text",
                        "comment": "Synthetic Osaka item comment",
                        "lat": 34.69,
                        "lng": 135.50,
                        "price": 12.5,
                        "status": "booked",
                        "gpx": null,
                        "links": ["https://example.invalid/osaka-item"],
                        "place": scenario_place_full(951, "Osaka Synthetic Museum", "Osaka", "Synthetic Osaka place description.", 34.69, 135.50, Some("1")),
                        "day_id": 911,
                        "image": "/api/assets/synthetic-item.png",
                        "image_id": 1,
                        "images": [{"id": 1, "url": "/api/assets/synthetic-item.png"}],
                        "paid_by": "owner",
                        "attachments": []
                    }
                ],
                "bookings": [
                    {
                        "id": 931,
                        "type": "hotel",
                        "label": "Synthetic Osaka Booking",
                        "reference": "REF-OSAKA",
                        "notes": "Synthetic Osaka booking notes",
                        "day_id": 911,
                        "attachments": [
                            {
                                "id": 941,
                                "filename": "osaka-booking.pdf",
                                "file_size": 123,
                                "stored_filename": "synthetic-stored.pdf",
                                "uploaded_by": "owner"
                            }
                        ]
                    }
                ]
            },
            {
                "id": 912,
                "label": "Kyoto Day",
                "dt": "2026-04-02",
                "notes": null,
                "items": [
                    {
                        "id": 922,
                        "time": "11:00",
                        "text": "Synthetic Kyoto item text",
                        "comment": null,
                        "lat": null,
                        "lng": null,
                        "price": null,
                        "status": "optional",
                        "gpx": null,
                        "links": null,
                        "place": {
                            "id": 952,
                            "name": "Kyoto Synthetic Garden",
                            "description": "Synthetic Kyoto place description."
                        },
                        "day_id": 912,
                        "image": null,
                        "image_id": null,
                        "images": [],
                        "paid_by": null,
                        "attachments": []
                    }
                ],
                "bookings": []
            }
        ]
    })
}

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture file")).unwrap()
}

async fn connect_conformance_mock() -> (
    rmcp::service::RunningService<RoleClient, ()>,
    tokio::task::JoinHandle<rmcp::service::QuitReason>,
    MockServer,
) {
    let categories = fixture("categories.json");
    let packing = fixture("packing.json");
    let checklists = fixture("checklists.json");
    let providers = fixture("providers.json");
    let social = fixture("social.json");

    let mock = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/trips" => MockReply::json(200, scenario_trip_list()),
        "/api/trips/901" => MockReply::json(200, scenario_trip_detail()),
        "/api/places" => MockReply::json(200, scenario_places_list()),
        "/api/places/951" => MockReply::json(200, scenario_place_detail(951)),
        "/api/places/952" => MockReply::json(200, scenario_place_detail(952)),
        "/api/places/953" => MockReply::json(200, scenario_place_detail(953)),
        "/api/categories" => MockReply::json(200, categories.clone()),
        "/api/trips/901/balance" => MockReply::text(404, r#"{"detail":"Not found"}"#),
        "/api/trips/901/share" => MockReply::json(
            200,
            json!({"url": "/s/t/synthetic-secret-token", "is_full_access": false}),
        ),
        "/api/trips/invitations" => MockReply::json(200, social["pending_invitations"].clone()),
        "/api/trips/901/packing" => MockReply::json(200, packing["default_entries"].clone()),
        "/api/trips/901/packing-lists" => MockReply::json(200, packing["named_lists"].clone()),
        "/api/trips/901/checklist" => MockReply::json(200, checklists["default_entries"].clone()),
        "/api/trips/901/checklists" => MockReply::json(200, checklists["named_lists"].clone()),
        "/api/completions/bulk" => MockReply::json(200, providers["resolve"].clone()),
        path if path.starts_with("/api/completions/search?q=") => {
            MockReply::json(200, providers["search"].clone())
        }
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let config = test_config(&mock.base_url());
    let (server_io, client_io) = tokio::io::duplex(128 * 1024);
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

#[tokio::test]
async fn all_read_tools_have_valid_schemas_annotations_and_snapshot() {
    let (client, server_task, _mock) = connect_conformance_mock().await;
    let tools = client.list_tools(None).await.expect("tools/list").tools;
    let mut names: Vec<String> = tools.iter().map(|tool| tool.name.to_string()).collect();
    names.sort();
    assert_eq!(
        names,
        READ_TOOL_NAMES
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    );
    assert!(!names.iter().any(|name| {
        [
            "create_",
            "update_",
            "delete_",
            "set_",
            "add_",
            "rename_",
            "share_trip",
            "unshare_",
            "invite_",
            "accept_",
            "decline_",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    }));

    for tool in &tools {
        assert!(
            tool.description
                .as_deref()
                .is_some_and(|description| !description.trim().is_empty()),
            "missing description for {}",
            tool.name
        );
        assert_eq!(
            tool.input_schema.get("type").and_then(Value::as_str),
            Some("object"),
            "invalid input schema root for {}",
            tool.name
        );
        let properties = tool.input_schema.get("properties");
        assert!(
            properties.and_then(Value::as_object).is_some(),
            "missing properties object for {}",
            tool.name
        );
        assert_eq!(
            tool.input_schema.get("additionalProperties"),
            Some(&json!(false)),
            "additionalProperties should be false for {}",
            tool.name
        );
        let annotations = tool.annotations.as_ref().expect("annotations present");
        assert_eq!(
            annotations.read_only_hint,
            Some(true),
            "readOnlyHint missing for {}",
            tool.name
        );
        assert_eq!(
            annotations.destructive_hint,
            Some(false),
            "destructiveHint wrong for {}",
            tool.name
        );
        let expected_open_world = matches!(tool.name.as_ref(), "search_places" | "resolve_places");
        assert_eq!(
            annotations.open_world_hint,
            Some(expected_open_world),
            "openWorldHint wrong for {}",
            tool.name
        );
    }

    // required/selector fields exposed in schemas.
    let by_name: std::collections::HashMap<&str, &rmcp::model::Tool> = tools
        .iter()
        .map(|tool| (tool.name.as_ref(), tool))
        .collect();
    assert_eq!(
        by_name["get_trip"].input_schema.get("required"),
        Some(&json!(["trip_id"]))
    );
    assert_eq!(
        by_name["list_bookings"].input_schema.get("required"),
        Some(&json!(["trip_id"]))
    );
    assert_eq!(
        by_name["list_trip_items"].input_schema.get("required"),
        Some(&json!(["trip_id"]))
    );
    assert_eq!(
        by_name["get_places"].input_schema.get("required"),
        Some(&json!(["place_ids"]))
    );
    assert_eq!(
        by_name["get_trip_days"].input_schema.get("required"),
        Some(&json!(["trip_id"]))
    );
    assert_eq!(
        by_name["get_trip_attachment"].input_schema.get("required"),
        Some(&json!(["trip_id", "attachment_id"]))
    );
    assert!(by_name["get_trip_days"]
        .input_schema
        .get("properties")
        .unwrap()
        .get("day_ids")
        .is_some());

    let snapshot_value: Value = Value::Array(
        tools
            .iter()
            .map(|tool| serde_json::to_value(tool).expect("serialize tool"))
            .collect(),
    );
    let snapshot_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/read_tools.schema.json");
    if std::env::var("UPDATE_SNAPSHOT").as_deref() == Ok("1") {
        std::fs::create_dir_all(snapshot_path.parent().unwrap()).unwrap();
        let mut text = serde_json::to_string_pretty(&snapshot_value).unwrap();
        text.push('\n');
        std::fs::write(&snapshot_path, text).unwrap();
    }
    let snapshot_text = std::fs::read_to_string(&snapshot_path).unwrap_or_else(|err| {
        panic!(
            "missing schema snapshot {}: {err}; run with UPDATE_SNAPSHOT=1",
            snapshot_path.display()
        )
    });
    let snapshot: Value = serde_json::from_str(&snapshot_text).expect("snapshot JSON");
    assert_eq!(snapshot_value, snapshot);

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn scenario_1_to_4_from_product_contract_are_satisfied() {
    let (client, server_task, _mock) = connect_conformance_mock().await;

    // scenario 1: Japan summary from list_trips + get_trip only.
    let japan = structured(
        call(
            &client,
            "list_trips",
            json!({"name_contains": "Japan", "include_archived": false}),
        )
        .await,
    );
    assert_eq!(japan["total"], json!(1));
    assert_eq!(japan["items"][0]["id"], json!(901));
    assert_eq!(
        japan["items"][0]["name"],
        json!("2026: Synthetic Japan - Osaka & Kansai")
    );
    let trip = structured(call(&client, "get_trip", json!({"trip_id": 901})).await);
    assert_eq!(
        trip["notes"],
        json!("Synthetic Japan trip notes for summary.")
    );
    assert_eq!(trip["days"][0]["label"], json!("Osaka Arrival"));
    let trip_place_names: BTreeSet<&str> = trip["places"]
        .as_array()
        .unwrap()
        .iter()
        .map(|place| place["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        trip_place_names,
        BTreeSet::from(["Kyoto Synthetic Garden", "Osaka Synthetic Museum"])
    );
    let trip_text = trip.to_string();
    for forbidden in [
        "Synthetic Osaka item text",
        "Synthetic Osaka Booking",
        "Synthetic Osaka place description.",
        "/s/t/synthetic-secret-token",
        "osaka-booking.pdf",
    ] {
        assert!(
            !trip_text.contains(forbidden),
            "scenario 1 get_trip leaked {forbidden:?}"
        );
    }
    let raw_trip_bytes = serde_json::to_string(&scenario_trip_detail())
        .unwrap()
        .len();
    let mcp_trip_bytes = serde_json::to_string(&trip).unwrap().len();
    assert!(
        mcp_trip_bytes < raw_trip_bytes,
        "compact get_trip should be smaller: raw={raw_trip_bytes} mcp={mcp_trip_bytes}"
    );
    eprintln!(
        "fixture response-size report: get_trip raw={raw_trip_bytes} bytes mcp={mcp_trip_bytes} bytes ratio={:.3}",
        mcp_trip_bytes as f64 / raw_trip_bytes as f64
    );

    // scenario 2: Osaka days by name and by IDs return the same day detail.
    let osaka_by_name = structured(
        call(
            &client,
            "get_trip_days",
            json!({"trip_id": 901, "name_contains": "Osaka"}),
        )
        .await,
    );
    assert_eq!(osaka_by_name["total"], json!(1));
    assert_eq!(osaka_by_name["items"][0]["id"], json!(911));
    assert_eq!(
        osaka_by_name["items"][0]["items"][0]["text"],
        json!("Synthetic Osaka item text")
    );
    assert_eq!(
        osaka_by_name["items"][0]["bookings"][0]["label"],
        json!("Synthetic Osaka Booking")
    );
    let osaka_by_ids = structured(
        call(
            &client,
            "get_trip_days",
            json!({"trip_id": 901, "day_ids": [911]}),
        )
        .await,
    );
    assert_eq!(osaka_by_ids, osaka_by_name);
    let unmatched = structured(
        call(
            &client,
            "get_trip_days",
            json!({"trip_id": 901, "name_contains": "Sapporo"}),
        )
        .await,
    );
    assert_eq!(unmatched["total"], json!(0));
    let item_place_keys: BTreeSet<&str> = osaka_by_name["items"][0]["items"][0]["place"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(item_place_keys, BTreeSet::from(["id", "name"]));

    // scenario 3: place depth for selected IDs, GPX optional.
    let place_ids: Vec<i64> = trip["places"]
        .as_array()
        .unwrap()
        .iter()
        .map(|place| place["id"].as_i64().unwrap())
        .collect();
    assert_eq!(place_ids, vec![952, 951]);
    let places = structured(call(&client, "get_places", json!({"place_ids": place_ids})).await);
    let detail_places = places["places"].as_array().unwrap();
    assert_eq!(detail_places.len(), 2);
    assert_eq!(detail_places[0]["id"], json!(952));
    assert_eq!(
        detail_places[0]["description"],
        json!("Synthetic Kyoto place description.")
    );
    assert!(detail_places[0].get("gpx").is_none());
    assert_eq!(detail_places[1]["id"], json!(951));
    assert_eq!(
        detail_places[1]["description"],
        json!("Synthetic Osaka place description.")
    );
    assert_eq!(detail_places[1]["lat"], json!(34.69));
    assert!(detail_places[1].get("gpx").is_none());
    let places_with_gpx = structured(
        call(
            &client,
            "get_places",
            json!({"place_ids": place_ids, "include_gpx": true}),
        )
        .await,
    );
    assert_eq!(places_with_gpx["places"][0]["gpx"], Value::Null);
    assert!(places_with_gpx["places"][1]["gpx"]
        .as_str()
        .unwrap()
        .contains("synthetic-osaka"));

    // scenario 4: global places include an unlinked place; trip-scoped cannot.
    let global_places = structured(call(&client, "list_places", json!({})).await);
    assert_eq!(global_places["total"], json!(3));
    let global_ids: BTreeSet<i64> = global_places["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|place| place["id"].as_i64().unwrap())
        .collect();
    assert!(global_ids.contains(&953));
    let scoped_places = structured(call(&client, "list_places", json!({"trip_id": 901})).await);
    assert_eq!(scoped_places["total"], json!(2));
    let scoped_ids: BTreeSet<i64> = scoped_places["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|place| place["id"].as_i64().unwrap())
        .collect();
    assert_eq!(scoped_ids, BTreeSet::from([951, 952]));
    assert!(scoped_ids.is_subset(&global_ids));
    assert!(!scoped_ids.contains(&953));

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn cross_domain_collection_envelopes_filters_and_limits() {
    let (client, server_task, mock) = connect_conformance_mock().await;

    let collection_calls = [
        ("list_trips", json!({"include_archived": true})),
        (
            "get_trip_days",
            json!({"trip_id": 901, "name_contains": "Osaka"}),
        ),
        ("list_bookings", json!({"trip_id": 901})),
        ("list_trip_items", json!({"trip_id": 901})),
        ("list_pending_invitations", json!({})),
        ("list_places", json!({})),
        ("list_categories", json!({})),
        ("list_packing_lists", json!({"trip_id": 901})),
        ("list_checklists", json!({"trip_id": 901})),
        ("get_packing_list", json!({"trip_id": 901})),
        ("get_checklist", json!({"trip_id": 901})),
    ];
    for (tool, arguments) in collection_calls {
        let value = structured(call(&client, tool, arguments).await);
        let object = value.as_object().expect("page envelope object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec!["has_more", "items", "limit", "offset", "total"],
            "unexpected page envelope for {tool}: {value}"
        );
        assert!(value["items"].is_array(), "{tool} items not array");
        assert!(value["total"].is_u64(), "{tool} total not integer");
        assert!(value["offset"].is_u64(), "{tool} offset not integer");
        assert!(value["limit"].is_u64(), "{tool} limit not integer");
        assert!(value["has_more"].is_boolean(), "{tool} has_more not bool");
    }

    // filtering before paging on list_trips.
    let page = structured(
        call(
            &client,
            "list_trips",
            json!({"include_archived": false, "limit": 1, "offset": 0}),
        )
        .await,
    );
    assert_eq!(page["total"], json!(2));
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["has_more"], json!(true));

    // limit=0 returns filtered/unfiltered totals only with unchanged envelope.
    let unfiltered_count = structured(call(&client, "list_trips", json!({"limit": 0})).await);
    assert_eq!(unfiltered_count["total"], json!(3));
    assert_eq!(unfiltered_count["items"], json!([]));
    assert_eq!(unfiltered_count["offset"], json!(0));
    assert_eq!(unfiltered_count["limit"], json!(0));
    assert_eq!(unfiltered_count["has_more"], json!(true));
    let filtered_count = structured(
        call(
            &client,
            "list_trips",
            json!({"include_archived": false, "limit": 0}),
        )
        .await,
    );
    assert_eq!(filtered_count["total"], json!(2));
    assert_eq!(filtered_count["items"], json!([]));
    assert_eq!(filtered_count["has_more"], json!(true));
    let days_count = structured(
        call(
            &client,
            "get_trip_days",
            json!({"trip_id": 901, "name_contains": "Osaka", "limit": 0}),
        )
        .await,
    );
    assert_eq!(days_count["total"], json!(1));
    assert_eq!(days_count["items"], json!([]));
    assert_eq!(days_count["limit"], json!(0));
    assert_eq!(days_count["has_more"], json!(true));
    let places_count = structured(call(&client, "list_places", json!({"limit": 0})).await);
    assert_eq!(places_count["total"], json!(3));
    assert_eq!(places_count["items"], json!([]));
    let checklist_count = structured(
        call(
            &client,
            "get_checklist",
            json!({"trip_id": 901, "limit": 0}),
        )
        .await,
    );
    assert_eq!(
        checklist_count
            .as_object()
            .expect("count envelope")
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["has_more", "items", "limit", "offset", "total"])
    );
    assert_eq!(checklist_count["items"], json!([]));
    assert_eq!(checklist_count["limit"], json!(0));

    // invalid ranges/limits are validation errors across domains and never
    // reach the backend.
    let requests_before = mock.request_count();
    let invalid_calls = [
        ("list_trips", json!({"id_min": 10, "id_max": 5})),
        ("list_trips", json!({"limit": 501})),
        (
            "get_trip_days",
            json!({"trip_id": 901, "day_id_min": 10, "day_id_max": 5}),
        ),
        (
            "get_trip_days",
            json!({"trip_id": 901, "name_contains": "Osaka", "limit": 26}),
        ),
        (
            "list_bookings",
            json!({"trip_id": 901, "id_min": 10, "id_max": 5}),
        ),
        (
            "list_trip_items",
            json!({"trip_id": 901, "id_min": 10, "id_max": 5}),
        ),
        ("list_trip_items", json!({"trip_id": 901, "limit": 501})),
        ("list_places", json!({"id_min": 10, "id_max": 5})),
        ("list_places", json!({"limit": 501})),
        ("list_categories", json!({"id_min": 10, "id_max": 5})),
        ("get_places", json!({"place_ids": []})),
        ("get_packing_list", json!({"trip_id": 901, "limit": 501})),
        ("get_checklist", json!({"trip_id": 901, "limit": 501})),
        ("list_pending_invitations", json!({"limit": 501})),
    ];
    for (tool, arguments) in invalid_calls {
        let result = call(&client, tool, arguments.clone()).await;
        assert_eq!(
            result.is_error,
            Some(true),
            "{tool} {arguments} should fail"
        );
        let value = result
            .structured_content
            .expect("structured validation error");
        assert!(
            value["error"]["code"].is_string(),
            "missing error code for {tool} {arguments}: {value}"
        );
        if !arguments.to_string().contains("offset") {
            assert_eq!(
                value["error"]["code"],
                json!("invalid_input"),
                "{tool} {arguments} should be invalid_input: {value}"
            );
        }
    }
    assert_eq!(
        mock.request_count(),
        requests_before,
        "invalid range/limit/selector calls must not hit the backend"
    );

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn default_outputs_exclude_detail_while_targeted_tools_include_it() {
    let (client, server_task, _mock) = connect_conformance_mock().await;

    let list_trips =
        structured(call(&client, "list_trips", json!({"include_archived": true})).await);
    let list_trips_text = list_trips.to_string();
    for forbidden in [
        "Synthetic Japan trip notes",
        "Synthetic Osaka day notes",
        "days\"",
        "places\"",
    ] {
        assert!(
            !list_trips_text.contains(forbidden),
            "list_trips leaked {forbidden:?}"
        );
    }
    for item in list_trips["items"].as_array().unwrap() {
        assert_eq!(item.as_object().unwrap().len(), 6);
    }

    let get_trip = structured(call(&client, "get_trip", json!({"trip_id": 901})).await);
    let get_trip_text = get_trip.to_string();
    for forbidden in [
        "\"items\"",
        "\"bookings\"",
        "Synthetic Osaka item text",
        "Synthetic Osaka Booking",
        "Synthetic Osaka place description.",
        "/s/t/",
        "synthetic-secret-token",
        "osaka-booking.pdf",
        "Synthetic stored",
    ] {
        assert!(
            !get_trip_text.contains(forbidden),
            "get_trip leaked {forbidden:?}"
        );
    }

    let list_items = structured(call(&client, "list_trip_items", json!({"trip_id": 901})).await);
    let list_items_text = list_items.to_string();
    assert!(!list_items_text.contains("Synthetic Osaka place description."));
    assert!(!list_items_text.contains("\"gpx\""));
    assert!(!list_items_text.contains("\"images\""));

    let list_bookings = structured(call(&client, "list_bookings", json!({"trip_id": 901})).await);
    let list_bookings_text = list_bookings.to_string();
    assert!(!list_bookings_text.contains("synthetic-stored.pdf"));

    let list_places = structured(call(&client, "list_places", json!({})).await);
    let list_places_text = list_places.to_string();
    assert!(!list_places_text.contains("Synthetic Osaka place description."));
    assert!(!list_places_text.contains("\"gpx\""));

    let list_categories = structured(call(&client, "list_categories", json!({})).await);
    assert!(!list_categories.to_string().contains("favicon"));

    let packing_meta =
        structured(call(&client, "list_packing_lists", json!({"trip_id": 901})).await);
    let packing_meta_text = packing_meta.to_string();
    assert!(!packing_meta_text.contains("Synthetic rain jacket"));
    assert!(!packing_meta_text.contains("\"packed\""));

    let checklist_meta =
        structured(call(&client, "list_checklists", json!({"trip_id": 901})).await);
    let checklist_meta_text = checklist_meta.to_string();
    assert!(!checklist_meta_text.contains("Synthetic passport check"));
    assert!(!checklist_meta_text.contains("\"checked\""));

    // targeted tools do include the detail.
    let days = structured(
        call(
            &client,
            "get_trip_days",
            json!({"trip_id": 901, "day_ids": [911]}),
        )
        .await,
    );
    assert!(days.to_string().contains("Synthetic Osaka item text"));
    assert!(days.to_string().contains("Synthetic Osaka Booking"));
    let places = structured(call(&client, "get_places", json!({"place_ids": [951]})).await);
    assert!(places
        .to_string()
        .contains("Synthetic Osaka place description."));
    assert!(places["places"][0].get("gpx").is_none());
    let places_gpx = structured(
        call(
            &client,
            "get_places",
            json!({"place_ids": [951], "include_gpx": true}),
        )
        .await,
    );
    assert!(places_gpx["places"][0].get("gpx").is_some());
    let packing = structured(call(&client, "get_packing_list", json!({"trip_id": 901})).await);
    assert!(packing.to_string().contains("Synthetic rain jacket"));
    let checklist = structured(call(&client, "get_checklist", json!({"trip_id": 901})).await);
    assert!(checklist.to_string().contains("Synthetic passport check"));

    // provider lookups are clearly no-save and do not expose share URL.
    let search = structured(call(&client, "search_places", json!({"query": "synthetic"})).await);
    assert_eq!(search["saved"], json!(false));
    let resolve =
        structured(call(&client, "resolve_places", json!({"queries": ["synthetic"]})).await);
    assert_eq!(resolve["saved"], json!(false));

    // share URL is exposed only by get_trip_share.
    let share = structured(call(&client, "get_trip_share", json!({"trip_id": 901})).await);
    assert_eq!(share["shared"], json!(true));
    assert_eq!(share["url"], json!("/s/t/synthetic-secret-token"));
    let balance = structured(call(&client, "get_trip_balance", json!({"trip_id": 901})).await);
    assert_eq!(balance["available"], json!(false));

    client.cancel().await.unwrap();
    let _ = server_task.await;
}
