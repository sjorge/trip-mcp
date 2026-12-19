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

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture file")).unwrap()
}

fn json_len(value: &Value) -> usize {
    serde_json::to_string(value).expect("serialize").len()
}

async fn call(
    client: &rmcp::service::RunningService<RoleClient, ()>,
    name: &'static str,
    arguments: Value,
) -> Value {
    let result = client
        .call_tool(CallToolRequestParams::new(name).with_arguments(args(arguments)))
        .await
        .expect("call_tool request");
    assert_eq!(result.is_error, Some(false), "tool {name}: {result:?}");
    result.structured_content.expect("structured output")
}

/// P5-2 CI-safe structural invariants and fixture-based context budget
/// thresholds. Production text is never committed: assertions use synthetic
/// fixtures and structural shape, not real trip wording.
#[tokio::test]
async fn context_budget_and_summary_quality_invariants() {
    let trip_detail = fixture("trip_detail.json");
    let places = fixture("places.json");
    let packing = fixture("packing.json");
    let checklists = fixture("checklists.json");

    let trip_response = trip_detail.clone();
    let places_response = places["list"].clone();
    let packing_default = packing["default_entries"].clone();
    let packing_named = packing["named_lists"].clone();
    let checklist_default = checklists["default_entries"].clone();
    let checklist_named = checklists["named_lists"].clone();

    let mock = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/trips/101" => MockReply::json(200, trip_response.clone()),
        "/api/places" => MockReply::json(200, places_response.clone()),
        "/api/trips/101/packing" => MockReply::json(200, packing_default.clone()),
        "/api/trips/101/packing-lists" => MockReply::json(200, packing_named.clone()),
        "/api/trips/101/checklist" => MockReply::json(200, checklist_default.clone()),
        "/api/trips/101/checklists" => MockReply::json(200, checklist_named.clone()),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let config = Config {
        mode: Mode::Stdio,
        api_url: mock.base_url(),
        auth: Auth::ApiToken(SecretString::from("synthetic-token")),
        read_only: true,
        log_filter: "trip_mcp=warn".to_string(),
        warnings: Vec::new(),
    };
    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
    let server = TripMcpServer::from_config(&config).unwrap();
    let server_task = tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server initialize");
        running.waiting().await.expect("server wait")
    });
    let client: rmcp::service::RunningService<RoleClient, ()> =
        ().serve(client_io).await.expect("client initialize");

    let trip = call(&client, "get_trip", json!({"trip_id": 101})).await;
    let days = call(
        &client,
        "get_trip_days",
        json!({"trip_id": 101, "day_ids": [201]}),
    )
    .await;
    let places_out = call(&client, "list_places", json!({})).await;
    let packing_meta = call(&client, "list_packing_lists", json!({"trip_id": 101})).await;
    let packing_default_out = call(&client, "get_packing_list", json!({"trip_id": 101})).await;
    let checklist_meta = call(&client, "list_checklists", json!({"trip_id": 101})).await;
    let checklist_default_out = call(&client, "get_checklist", json!({"trip_id": 101})).await;

    let raw_trip = json_len(&trip_detail);
    let raw_places = json_len(&places["list"]);
    let raw_packing = json_len(&packing["default_entries"]) + json_len(&packing["named_lists"]);
    let raw_checklist =
        json_len(&checklists["default_entries"]) + json_len(&checklists["named_lists"]);

    let mcp_trip = json_len(&trip);
    let mcp_days = json_len(&days);
    let mcp_places = json_len(&places_out);
    let mcp_packing_meta = json_len(&packing_meta);
    let mcp_packing_entries = json_len(&packing_default_out);
    let mcp_checklist_meta = json_len(&checklist_meta);
    let mcp_checklist_entries = json_len(&checklist_default_out);

    let ratio = |mcp: usize, raw: usize| mcp as f64 / raw.max(1) as f64;
    let trip_ratio = ratio(mcp_trip, raw_trip);
    let days_ratio = ratio(mcp_days, raw_trip);
    let places_ratio = ratio(mcp_places, raw_places);
    let packing_meta_ratio = ratio(mcp_packing_meta, raw_packing);
    let packing_entries_ratio = ratio(mcp_packing_entries, raw_packing);
    let checklist_meta_ratio = ratio(mcp_checklist_meta, raw_checklist);
    let checklist_entries_ratio = ratio(mcp_checklist_entries, raw_checklist);

    eprintln!(
        "context budget (fixture): get_trip {mcp_trip}/{raw_trip}={trip_ratio:.3}; get_trip_days {mcp_days}/{raw_trip}={days_ratio:.3}; list_places {mcp_places}/{raw_places}={places_ratio:.3}; list_packing_lists {mcp_packing_meta}/{raw_packing}={packing_meta_ratio:.3}; get_packing_list {mcp_packing_entries}/{raw_packing}={packing_entries_ratio:.3}; list_checklists {mcp_checklist_meta}/{raw_checklist}={checklist_meta_ratio:.3}; get_checklist {mcp_checklist_entries}/{raw_checklist}={checklist_entries_ratio:.3}"
    );

    // documented CI-safe thresholds.
    assert!(
        trip_ratio <= 0.70,
        "get_trip ratio too high: {trip_ratio:.3}"
    );
    assert!(
        days_ratio <= 0.70,
        "get_trip_days ratio too high: {days_ratio:.3}"
    );
    assert!(
        places_ratio <= 0.85,
        "list_places ratio too high: {places_ratio:.3}"
    );
    assert!(
        packing_meta_ratio <= 0.85,
        "list_packing_lists ratio too high: {packing_meta_ratio:.3}"
    );
    assert!(
        packing_entries_ratio <= 1.00,
        "get_packing_list ratio too high: {packing_entries_ratio:.3}"
    );
    assert!(
        checklist_meta_ratio <= 0.85,
        "list_checklists ratio too high: {checklist_meta_ratio:.3}"
    );
    assert!(
        checklist_entries_ratio <= 1.00,
        "get_checklist ratio too high: {checklist_entries_ratio:.3}"
    );

    // structural compactness for get_trip.
    let trip_text = trip.to_string();
    for forbidden in [
        "Synthetic museum visit",
        "Synthetic item comment",
        "Synthetic Hotel Booking",
        "CONF-EXAMPLE-001",
        "Synthetic place description",
        "example-confirmation.pdf",
        "/s/t/",
        "\"items\"",
        "\"bookings\"",
        "\"description\"",
        "\"gpx\"",
        "\"links\"",
    ] {
        assert!(
            !trip_text.contains(forbidden),
            "get_trip leaked {forbidden}"
        );
    }
    let mut journey_keys: Vec<&str> = trip
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    journey_keys.sort_unstable();
    assert_eq!(
        journey_keys,
        vec![
            "archival_review",
            "archived",
            "collaborators",
            "currency",
            "days",
            "id",
            "name",
            "notes",
            "places",
            "shared"
        ]
    );

    // summary-quality regression assertions: notes, day labels/notes, and place
    // names are all present and counts match the raw trip.
    assert_eq!(trip["notes"], trip_detail["notes"]);
    assert_eq!(trip["days"][0]["label"], trip_detail["days"][0]["label"]);
    assert_eq!(trip["days"][0]["notes"], trip_detail["days"][0]["notes"]);
    assert_eq!(
        trip["days"][0]["item_count"],
        json!(trip_detail["days"][0]["items"].as_array().unwrap().len())
    );
    assert_eq!(
        trip["days"][0]["booking_count"],
        json!(trip_detail["days"][0]["bookings"].as_array().unwrap().len())
    );
    assert_eq!(
        trip["places"].as_array().unwrap().len(),
        trip_detail["places"].as_array().unwrap().len()
    );

    // targeted reads include detail but stay bounded by selectors/paging.
    assert!(days["items"][0]["items"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Synthetic museum"));
    assert_eq!(days["items"][0]["bookings"].as_array().unwrap().len(), 1);
    assert!(days["items"][0]["items"][0].get("gpx").is_none());
    assert!(!packing_meta.to_string().contains("Synthetic rain jacket"));
    assert!(!checklist_meta
        .to_string()
        .contains("Synthetic passport check"));
    assert!(packing_default_out
        .to_string()
        .contains("Synthetic rain jacket"));
    assert!(!packing_default_out
        .to_string()
        .contains("Synthetic flashlight"));
    assert!(checklist_default_out
        .to_string()
        .contains("Synthetic passport check"));
    assert!(!checklist_default_out
        .to_string()
        .contains("Synthetic water plants"));
    assert_eq!(packing_meta["total"], json!(3));
    assert_eq!(checklist_meta["total"], json!(3));
    assert_eq!(places_out["limit"], json!(20));
    assert_eq!(days["limit"], json!(3));

    client.cancel().await.unwrap();
    let _ = server_task.await;
}
