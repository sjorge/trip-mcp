use rmcp::model::CallToolRequestParams;
use rmcp::{RoleClient, ServiceExt};
use secrecy::SecretString;
use serde_json::{json, Value};

use trip_mcp::config::{Auth, Config, Mode};
use trip_mcp::tools::registry::TripMcpServer;

fn args(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().expect("object arguments").clone()
}

fn live_config() -> Option<(Config, String, String)> {
    let api_url = std::env::var("TRIP_API_URL").ok()?;
    let token = std::env::var("TRIP_API_TOKEN").ok()?;
    let config = Config {
        mode: Mode::Stdio,
        api_url: api_url.clone(),
        auth: Auth::ApiToken(SecretString::from(token.clone())),
        read_only: true,
        log_filter: "trip_mcp=warn".to_string(),
        warnings: Vec::new(),
    };
    Some((config, api_url, token))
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
    assert_eq!(
        result.is_error,
        Some(false),
        "tool {name} failed: {result:?}"
    );
    result.structured_content.expect("structured output")
}

fn json_len(value: &Value) -> usize {
    serde_json::to_string(value).expect("serialize").len()
}

/// Opt-in raw-vs-MCP response-size report on representative live trips.
/// Run with TRIP_API_URL and TRIP_API_TOKEN set; otherwise skips cleanly.
/// Prints only sizes/ratios/IDs, never trip content.
#[tokio::test]
async fn live_response_size_report() {
    let Some((config, api_url, token)) = live_config() else {
        eprintln!("skipping live response-size report: set TRIP_API_URL and TRIP_API_TOKEN");
        return;
    };
    let (server_io, client_io) = tokio::io::duplex(4 * 1024 * 1024);
    let server = TripMcpServer::from_config(&config).expect("build live server");
    let server_task = tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server initialize");
        running.waiting().await.expect("server wait")
    });
    let client: rmcp::service::RunningService<RoleClient, ()> =
        ().serve(client_io).await.expect("client initialize");
    let http = reqwest::Client::new();
    let base = api_url.trim_end_matches('/').to_string();

    let raw_len = |path: String| {
        let http = http.clone();
        let token = token.clone();
        let base = base.clone();
        async move {
            let response = http
                .get(format!("{base}{path}"))
                .header("X-Api-Token", token)
                .send()
                .await
                .expect("raw request");
            assert!(response.status().is_success(), "raw request {path} failed");
            response.bytes().await.expect("raw bytes").len()
        }
    };

    let all_trips = call(
        &client,
        "list_trips",
        json!({"include_archived": true, "limit": 100}),
    )
    .await;
    let mut trip_ids: Vec<(i64, u64)> = all_trips["items"]
        .as_array()
        .expect("trip items")
        .iter()
        .map(|item| {
            (
                item["id"].as_i64().unwrap(),
                item["day_count"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    trip_ids.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    trip_ids.truncate(2);
    assert!(!trip_ids.is_empty(), "expected at least one live trip");

    let raw_places_len = raw_len("/api/places".to_string()).await;
    let mcp_places = call(&client, "list_places", json!({"limit": 100})).await;
    let mcp_places_len = json_len(&mcp_places);
    println!(
        "size report list_places(global): raw={raw_places_len} mcp={mcp_places_len} ratio={:.3}",
        mcp_places_len as f64 / raw_places_len.max(1) as f64
    );

    for (trip_id, day_count) in trip_ids {
        let raw_trip_len = raw_len(format!("/api/trips/{trip_id}")).await;
        let trip = call(&client, "get_trip", json!({"trip_id": trip_id})).await;
        let mcp_trip_len = json_len(&trip);
        println!(
            "size report get_trip trip={trip_id} days={day_count}: raw={raw_trip_len} mcp={mcp_trip_len} ratio={:.3}",
            mcp_trip_len as f64 / raw_trip_len.max(1) as f64
        );
        if day_count >= 5 {
            assert!(mcp_trip_len < raw_trip_len);
        }

        let first_day_id = trip["days"]
            .as_array()
            .and_then(|days| days.first())
            .and_then(|day| day["id"].as_i64());
        if let Some(day_id) = first_day_id {
            let days = call(
                &client,
                "get_trip_days",
                json!({"trip_id": trip_id, "day_ids": [day_id]}),
            )
            .await;
            let mcp_days_len = json_len(&days);
            println!(
                "size report get_trip_days trip={trip_id} day={day_id}: raw_trip={raw_trip_len} mcp={mcp_days_len} ratio={:.3}",
                mcp_days_len as f64 / raw_trip_len.max(1) as f64
            );
            assert!(mcp_days_len < raw_trip_len);
        }

        let scoped = call(
            &client,
            "list_places",
            json!({"trip_id": trip_id, "limit": 100}),
        )
        .await;
        let scoped_len = json_len(&scoped);
        println!(
            "size report list_places(trip={trip_id}): raw_trip={raw_trip_len} mcp={scoped_len} ratio={:.3}",
            scoped_len as f64 / raw_trip_len.max(1) as f64
        );

        let raw_packing_len = raw_len(format!("/api/trips/{trip_id}/packing")).await;
        let packing_meta = call(&client, "list_packing_lists", json!({"trip_id": trip_id})).await;
        let packing_meta_len = json_len(&packing_meta);
        println!(
            "size report list_packing_lists trip={trip_id}: raw_packing={raw_packing_len} mcp={packing_meta_len} ratio={:.3}",
            packing_meta_len as f64 / raw_packing_len.max(1) as f64
        );
        let packing = call(
            &client,
            "get_packing_list",
            json!({"trip_id": trip_id, "limit": 100}),
        )
        .await;
        let packing_len = json_len(&packing);
        println!(
            "size report get_packing_list(default) trip={trip_id}: raw_packing={raw_packing_len} mcp={packing_len} ratio={:.3}",
            packing_len as f64 / raw_packing_len.max(1) as f64
        );

        let raw_checklist_len = raw_len(format!("/api/trips/{trip_id}/checklist")).await;
        let checklist_meta = call(&client, "list_checklists", json!({"trip_id": trip_id})).await;
        let checklist_meta_len = json_len(&checklist_meta);
        println!(
            "size report list_checklists trip={trip_id}: raw_checklist={raw_checklist_len} mcp={checklist_meta_len} ratio={:.3}",
            checklist_meta_len as f64 / raw_checklist_len.max(1) as f64
        );
        let checklist = call(
            &client,
            "get_checklist",
            json!({"trip_id": trip_id, "limit": 100}),
        )
        .await;
        let checklist_len = json_len(&checklist);
        println!(
            "size report get_checklist(default) trip={trip_id}: raw_checklist={raw_checklist_len} mcp={checklist_len} ratio={:.3}",
            checklist_len as f64 / raw_checklist_len.max(1) as f64
        );
    }

    client.cancel().await.expect("cancel client");
    let _ = server_task.await;
}
