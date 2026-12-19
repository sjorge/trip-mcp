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

/// Opt-in real-instance acceptance check (P2-1 / §4.4 scenario 1).
/// Run with TRIP_API_URL and TRIP_API_TOKEN set; otherwise skips cleanly.
/// Prints only counts/IDs/keys, never trip notes or item/place text.
#[tokio::test]
async fn live_japan_trip_identified_and_summarised_from_list_and_get_only() {
    let Some(config) = live_config() else {
        eprintln!("skipping live P2-1 test: set TRIP_API_URL and TRIP_API_TOKEN");
        return;
    };
    let (server_io, client_io) = tokio::io::duplex(128 * 1024);
    let server = TripMcpServer::from_config(&config).expect("build live server");
    let server_task = tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server initialize");
        running.waiting().await.expect("server wait")
    });
    let client: rmcp::service::RunningService<RoleClient, ()> =
        ().serve(client_io).await.expect("client initialize");

    let active = client
        .call_tool(
            CallToolRequestParams::new("list_trips").with_arguments(args(json!({
                "name_contains": "Japan",
                "include_archived": false
            }))),
        )
        .await
        .expect("list_trips active call");
    assert_eq!(active.is_error, Some(false));
    let active = active.structured_content.expect("active structured output");
    let active_total = active["total"].as_u64().expect("total");
    assert!(active_total >= 1, "expected active Japan trips");
    let active_items = active["items"].as_array().expect("items");
    assert!(active_items
        .iter()
        .all(|item| item["archived"] == json!(false)));
    for item in active_items {
        let keys: Vec<&str> = item
            .as_object()
            .expect("item object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(item.as_object().unwrap().len(), 6, "compact keys: {keys:?}");
        assert!(!keys.contains(&"notes"));
    }

    let all = client
        .call_tool(
            CallToolRequestParams::new("list_trips").with_arguments(args(json!({
                "name_contains": "Japan",
                "include_archived": true,
                "limit": 100
            }))),
        )
        .await
        .expect("list_trips all call");
    assert_eq!(all.is_error, Some(false));
    let all = all.structured_content.expect("all structured output");
    let all_total = all["total"].as_u64().expect("all total");
    assert!(all_total >= active_total);

    let items = all["items"].as_array().expect("all items");
    let detailed = items
        .iter()
        .filter(|item| item["archived"] == json!(true))
        .max_by_key(|item| item["day_count"].as_u64().unwrap_or(0))
        .expect("archived detailed Japan trip");
    let trip_id = detailed["id"].as_i64().expect("trip id");
    let listed_day_count = detailed["day_count"].as_u64().expect("day count");

    let detail = client
        .call_tool(
            CallToolRequestParams::new("get_trip")
                .with_arguments(args(json!({"trip_id": trip_id}))),
        )
        .await
        .expect("get_trip call");
    assert_eq!(detail.is_error, Some(false));
    let detail = detail.structured_content.expect("detail structured output");
    let detail_obj = detail.as_object().expect("detail object");
    let mut top_keys: Vec<&str> = detail_obj.keys().map(String::as_str).collect();
    top_keys.sort_unstable();
    assert_eq!(
        top_keys,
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
    assert_eq!(detail["id"], json!(trip_id));
    let days = detail["days"].as_array().expect("days array");
    assert_eq!(days.len() as u64, listed_day_count);
    for day in days {
        let mut day_keys: Vec<&str> = day
            .as_object()
            .expect("day object")
            .keys()
            .map(String::as_str)
            .collect();
        day_keys.sort_unstable();
        assert_eq!(
            day_keys,
            vec![
                "booking_count",
                "date",
                "id",
                "item_count",
                "label",
                "notes"
            ]
        );
    }
    let places = detail["places"].as_array().expect("places array");
    for place in places {
        let mut place_keys: Vec<&str> = place
            .as_object()
            .expect("place object")
            .keys()
            .map(String::as_str)
            .collect();
        place_keys.sort_unstable();
        assert_eq!(place_keys, vec!["id", "name"]);
    }
    let text = detail.to_string();
    assert!(!text.contains("/s/t/"), "share URL leaked");
    assert!(!text.contains("\"items\""), "itinerary items leaked");
    assert!(!text.contains("\"bookings\""), "bookings leaked");
    assert!(
        !text.contains("\"description\""),
        "place descriptions leaked"
    );

    println!(
        "live P2-1: list_trips(Japan, include_archived=false) total={active_total} ids={:?}; list_trips(include_archived=true) total={all_total}; get_trip(id={trip_id}) days={} places={} collaborators={} shared={} top_keys={top_keys:?}",
        active_items.iter().map(|i| i["id"].as_i64().unwrap_or(0)).collect::<Vec<_>>(),
        days.len(),
        places.len(),
        detail["collaborators"].as_array().map(Vec::len).unwrap_or(0),
        detail["shared"]
    );

    client.cancel().await.expect("cancel client");
    let _ = server_task.await;
}
