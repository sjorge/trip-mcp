use rmcp::model::{CallToolRequestParams, ErrorCode};
use rmcp::service::ServiceError;
use rmcp::{RoleClient, ServiceExt};
use secrecy::SecretString;
use serde_json::{json, Value};

use trip_mcp::config::{Auth, Config, Mode};
use trip_mcp::tools::registry::TripMcpServer;

fn args(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().expect("object arguments").clone()
}

fn live_config(token: &str, api_url: &str) -> Config {
    Config {
        mode: Mode::Stdio,
        api_url: api_url.to_string(),
        auth: Auth::ApiToken(SecretString::from(token.to_string())),
        read_only: false,
        log_filter: "trip_mcp=warn".to_string(),
        warnings: Vec::new(),
    }
}

async fn connect(
    config: &Config,
) -> (
    rmcp::service::RunningService<RoleClient, ()>,
    tokio::task::JoinHandle<rmcp::service::QuitReason>,
) {
    let (server_io, client_io) = tokio::io::duplex(512 * 1024);
    let server = TripMcpServer::from_config(config).expect("build server");
    let server_task = tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server initialize");
        running.waiting().await.expect("server wait")
    });
    let client = ().serve(client_io).await.expect("client initialize");
    (client, server_task)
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
        "live tool {name} failed: {result:?}"
    );
    result.structured_content.expect("structured output")
}

async fn expect_error_code(
    client: &rmcp::service::RunningService<RoleClient, ()>,
    name: &'static str,
    arguments: Value,
    expected_code: &str,
) {
    let result = client
        .call_tool(CallToolRequestParams::new(name).with_arguments(args(arguments)))
        .await
        .expect("call_tool request");
    assert_eq!(
        result.is_error,
        Some(true),
        "expected tool error for {name}"
    );
    let structured = result.structured_content.expect("structured error");
    assert_eq!(
        structured["error"]["code"],
        json!(expected_code),
        "unexpected error for {name}: {structured}"
    );
}

/// P4-5 live full trip lifecycle regression against the disposable TRIP
/// instance: complete CRUD across all domains, PR #329 titled-link round trips
/// through MCP payloads, archived-trip restrictions, permission failures,
/// collaboration, and cleanup. Skips cleanly without live credentials.
#[tokio::test]
async fn live_complete_trip_lifecycle_with_archived_permission_and_pr329_checks() {
    let Ok(api_url) = std::env::var("TRIP_API_URL") else {
        eprintln!("skipping live P4-5 test: set TRIP_API_URL/TRIP_API_TOKEN/TRIP_TEST_USERNAME/TRIP_SECOND_*");
        return;
    };
    let Ok(api_token) = std::env::var("TRIP_API_TOKEN") else {
        eprintln!("skipping live P4-5 test: set TRIP_API_URL/TRIP_API_TOKEN/TRIP_TEST_USERNAME/TRIP_SECOND_*");
        return;
    };
    let Ok(owner_username) = std::env::var("TRIP_TEST_USERNAME") else {
        eprintln!("skipping live P4-5 test: set TRIP_API_URL/TRIP_API_TOKEN/TRIP_TEST_USERNAME/TRIP_SECOND_*");
        return;
    };
    let Ok(second_username) = std::env::var("TRIP_SECOND_USERNAME") else {
        eprintln!("skipping live P4-5 test: set TRIP_API_URL/TRIP_API_TOKEN/TRIP_TEST_USERNAME/TRIP_SECOND_*");
        return;
    };
    let Ok(second_token) = std::env::var("TRIP_SECOND_API_TOKEN") else {
        eprintln!("skipping live P4-5 test: set TRIP_API_URL/TRIP_API_TOKEN/TRIP_TEST_USERNAME/TRIP_SECOND_*");
        return;
    };

    let owner_config = live_config(&api_token, &api_url);
    let friend_config = live_config(&second_token, &api_url);
    let (owner, owner_task) = connect(&owner_config).await;
    let (friend, friend_task) = connect(&friend_config).await;

    // read-only mode against the live instance: only reads registered and
    // direct write calls are unknown tools, while read tools still work.
    let readonly_config = Config {
        read_only: true,
        ..live_config(&api_token, &api_url)
    };
    let (readonly, readonly_task) = connect(&readonly_config).await;
    let readonly_tools = readonly
        .list_tools(None)
        .await
        .expect("readonly tools/list")
        .tools;
    assert_eq!(readonly_tools.len(), 18);
    assert!(!readonly_tools.iter().any(|t| t.name == "create_trip"));
    match readonly
        .call_tool(
            CallToolRequestParams::new("create_trip")
                .with_arguments(args(json!({"name": "blocked"}))),
        )
        .await
    {
        Err(ServiceError::McpError(err)) => {
            assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
            assert!(err.message.to_lowercase().contains("tool not found"));
        }
        other => panic!("create_trip unexpectedly callable in read-only mode: {other:?}"),
    }
    let readonly_list = call(&readonly, "list_trips", json!({"limit": 1})).await;
    assert!(readonly_list["total"].as_u64().is_some());
    readonly.cancel().await.expect("cancel readonly client");
    let _ = readonly_task.await;

    let suffix = format!(
        "{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
            % 0xffff_ffff
    );
    let prefix = format!("P4-5-{suffix}");

    // --- Setup: category, two placed with titled links, duplicate place ---
    let category = call(
        &owner,
        "create_category",
        json!({"name": format!("{prefix}-cat"), "color": "#334455"}),
    )
    .await;
    let category_id = category["id"].as_i64().unwrap();

    let place_a = call(
        &owner,
        "create_place",
        json!({
            "name": format!("{prefix}-place-a"),
            "lat": 34.6937,
            "lng": 135.5023,
            "place": "Osaka",
            "category_id": category_id,
            "visited": true,
            "links": [{"url": "https://example.invalid/pr329-place", "title": "PR329 Place Create"}]
        }),
    )
    .await;
    let place_a_id = place_a["id"].as_i64().unwrap();
    assert_eq!(place_a["links"][0]["title"], json!("PR329 Place Create"));

    let place_a = call(
        &owner,
        "update_place",
        json!({
            "place_id": place_a_id,
            "links": [{"url": "https://example.invalid/pr329-place", "title": "PR329 Place Update"}]
        }),
    )
    .await;
    assert_eq!(place_a["links"][0]["title"], json!("PR329 Place Update"));

    // duplicate by feeding resolved titled links from output back into create.
    let place_a_dup = call(
        &owner,
        "create_place",
        json!({
            "name": format!("{prefix}-place-a-dup"),
            "lat": 34.6937,
            "lng": 135.5023,
            "place": "Osaka",
            "category_id": category_id,
            "links": place_a["links"]
        }),
    )
    .await;
    let place_a_dup_id = place_a_dup["id"].as_i64().unwrap();
    assert_eq!(
        place_a_dup["links"][0]["title"],
        json!("PR329 Place Update")
    );

    let place_b = call(
        &owner,
        "create_place",
        json!({
            "name": format!("{prefix}-place-b"),
            "lat": 35.0116,
            "lng": 135.7681,
            "place": "Kyoto",
            "category_id": category_id
        }),
    )
    .await;
    let place_b_id = place_b["id"].as_i64().unwrap();

    // --- Complete trip lifecycle ---
    let trip = call(
        &owner,
        "create_trip",
        json!({
            "name": format!("{prefix}-trip"),
            "currency": "JPY",
            "notes": "Synthetic lifecycle notes",
            "place_ids": [place_a_id, place_b_id]
        }),
    )
    .await;
    let trip_id = trip["id"].as_i64().unwrap();
    assert_eq!(trip["places"].as_array().unwrap().len(), 2);

    let trip = call(
        &owner,
        "update_trip",
        json!({"trip_id": trip_id, "archival_review": "Not archived yet"}),
    )
    .await;
    assert_eq!(trip["archival_review"], json!("Not archived yet"));

    let trip = call(
        &owner,
        "set_trip_places",
        json!({"trip_id": trip_id, "place_ids": [place_a_id]}),
    )
    .await;
    assert_eq!(trip["places"].as_array().unwrap().len(), 1);
    assert_eq!(trip["places"][0]["id"], json!(place_a_id));

    let day1 = call(
        &owner,
        "create_day",
        json!({
            "trip_id": trip_id,
            "label": "Osaka Day",
            "date": "2026-04-01",
            "notes": "Osaka day notes"
        }),
    )
    .await;
    let day1_id = day1["id"].as_i64().unwrap();
    let day2 = call(
        &owner,
        "create_day",
        json!({"trip_id": trip_id, "label": "Kyoto Day", "date": "2026-04-02"}),
    )
    .await;
    let day2_id = day2["id"].as_i64().unwrap();

    let item = call(
        &owner,
        "create_item",
        json!({
            "trip_id": trip_id,
            "day_id": day1_id,
            "text": "Synthetic lifecycle item",
            "status": "booked",
            "place": place_a_id,
            "paid_by": owner_username,
            "links": [{"url": "https://example.invalid/pr329-item", "title": "PR329 Item Create"}]
        }),
    )
    .await;
    let item_id = item["id"].as_i64().unwrap();
    assert_eq!(item["links"][0]["title"], json!("PR329 Item Create"));

    let item = call(
        &owner,
        "update_item",
        json!({
            "trip_id": trip_id,
            "day_id": day1_id,
            "item_id": item_id,
            "text": "Updated lifecycle item",
            "target_day_id": day2_id,
            "links": [{"url": "https://example.invalid/pr329-item", "title": "PR329 Item Update"}]
        }),
    )
    .await;
    assert_eq!(item["day_id"], json!(day2_id));
    assert_eq!(item["links"][0]["title"], json!("PR329 Item Update"));

    // duplicate item with resolved titled links output from update.
    let item_dup = call(
        &owner,
        "create_item",
        json!({
            "trip_id": trip_id,
            "day_id": day2_id,
            "text": "Synthetic lifecycle item duplicate",
            "links": item["links"]
        }),
    )
    .await;
    let item_dup_id = item_dup["id"].as_i64().unwrap();
    assert_eq!(item_dup["links"][0]["title"], json!("PR329 Item Update"));
    let _ = call(
        &owner,
        "delete_item",
        json!({"trip_id": trip_id, "day_id": day2_id, "item_id": item_dup_id}),
    )
    .await;

    let booking = call(
        &owner,
        "create_booking",
        json!({
            "trip_id": trip_id,
            "day_id": day1_id,
            "label": "Lifecycle Hotel",
            "type": "hotel",
            "reference": "LIFE-1"
        }),
    )
    .await;
    let booking_id = booking["id"].as_i64().unwrap();
    let booking = call(
        &owner,
        "update_booking",
        json!({
            "trip_id": trip_id,
            "booking_id": booking_id,
            "day_id": day2_id,
            "notes": "Moved to Kyoto day"
        }),
    )
    .await;
    assert_eq!(booking["label"], json!("Lifecycle Hotel"));
    assert_eq!(booking["day_id"], json!(day2_id));
    let _ = call(
        &owner,
        "delete_booking",
        json!({"trip_id": trip_id, "booking_id": booking_id}),
    )
    .await;

    // packing/checklists (default + named) remain for cascade cleanup by trip.
    let packing_meta = call(
        &owner,
        "create_packing_list",
        json!({"trip_id": trip_id, "name": format!("{prefix}-pack")}),
    )
    .await;
    let packing_id = packing_meta["id"].as_i64().unwrap();
    let _ = call(
        &owner,
        "add_packing_entry",
        json!({"trip_id": trip_id, "text": "Default item", "category": "clothes"}),
    )
    .await;
    let named_pack = call(
        &owner,
        "add_packing_entry",
        json!({"trip_id": trip_id, "list_id": packing_id, "text": "Named item", "category": "tech"}),
    )
    .await;
    let _ = call(
        &owner,
        "update_packing_entry",
        json!({"trip_id": trip_id, "list_id": packing_id, "entry_id": named_pack["id"], "packed": true}),
    )
    .await;
    let checklist_meta = call(
        &owner,
        "create_checklist",
        json!({"trip_id": trip_id, "name": format!("{prefix}-check")}),
    )
    .await;
    let checklist_id = checklist_meta["id"].as_i64().unwrap();
    let named_check = call(
        &owner,
        "add_checklist_entry",
        json!({"trip_id": trip_id, "list_id": checklist_id, "text": "Named check", "notify_dt": "2026-03-31T18:30:00"}),
    )
    .await;
    let _ = call(
        &owner,
        "update_checklist_entry",
        json!({"trip_id": trip_id, "list_id": checklist_id, "entry_id": named_check["id"], "checked": true}),
    )
    .await;

    // --- Sharing, collaboration, permissions ---
    let share = call(
        &owner,
        "share_trip",
        json!({"trip_id": trip_id, "is_full_access": false}),
    )
    .await;
    assert_eq!(share["shared"], json!(true));
    let share_url = share["url"].as_str().unwrap().to_string();
    let share_read = call(&owner, "get_trip_share", json!({"trip_id": trip_id})).await;
    assert_eq!(share_read["url"], json!(share_url));

    let _ = call(
        &owner,
        "invite_member",
        json!({"trip_id": trip_id, "user": second_username}),
    )
    .await;
    let pending = call(&friend, "list_pending_invitations", json!({})).await;
    assert!(pending["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == json!(trip_id)));
    let accepted = call(&friend, "accept_invitation", json!({"trip_id": trip_id})).await;
    assert_eq!(accepted["status"], json!("accepted"));
    let friend_trip = call(&friend, "get_trip", json!({"trip_id": trip_id})).await;
    assert_eq!(friend_trip["id"], json!(trip_id));
    assert!(!friend_trip.to_string().contains(&share_url));

    // permission failures remain real tool errors.
    expect_error_code(
        &friend,
        "update_place",
        json!({"place_id": place_a_id, "name": "Friend edit"}),
        "forbidden",
    )
    .await;
    expect_error_code(
        &friend,
        "delete_trip",
        json!({"trip_id": trip_id}),
        "forbidden",
    )
    .await;
    expect_error_code(
        &owner,
        "invite_member",
        json!({"trip_id": trip_id, "user": format!("{prefix}-missing-user")}),
        "not_found",
    )
    .await;

    // --- Archived trip restrictions and unarchive ---
    let archived = call(
        &owner,
        "update_trip",
        json!({"trip_id": trip_id, "archived": true}),
    )
    .await;
    assert_eq!(archived["archived"], json!(true));
    expect_error_code(
        &owner,
        "update_trip",
        json!({"trip_id": trip_id, "notes": "Should be blocked"}),
        "bad_request",
    )
    .await;
    expect_error_code(
        &owner,
        "create_day",
        json!({"trip_id": trip_id, "label": "Blocked day"}),
        "bad_request",
    )
    .await;
    expect_error_code(
        &owner,
        "create_item",
        json!({"trip_id": trip_id, "day_id": day1_id, "text": "Blocked item"}),
        "bad_request",
    )
    .await;
    expect_error_code(
        &owner,
        "create_booking",
        json!({"trip_id": trip_id, "day_id": day1_id, "label": "Blocked booking"}),
        "bad_request",
    )
    .await;
    expect_error_code(
        &owner,
        "delete_trip",
        json!({"trip_id": trip_id}),
        "bad_request",
    )
    .await;
    let unarchived = call(
        &owner,
        "update_trip",
        json!({"trip_id": trip_id, "archived": false}),
    )
    .await;
    assert_eq!(unarchived["archived"], json!(false));

    // --- Cleanup: unshare, delete trip/day/place/category ---
    let _ = call(&owner, "unshare_trip", json!({"trip_id": trip_id})).await;
    let _ = call(
        &owner,
        "delete_item",
        json!({"trip_id": trip_id, "day_id": day2_id, "item_id": item_id}),
    )
    .await;
    let _ = call(
        &owner,
        "delete_day",
        json!({"trip_id": trip_id, "day_id": day2_id}),
    )
    .await;
    let deleted_trip = call(&owner, "delete_trip", json!({"trip_id": trip_id})).await;
    assert_eq!(deleted_trip["deleted"], json!(true));
    for place_id in [place_a_dup_id, place_b_id, place_a_id] {
        let deleted = call(&owner, "delete_place", json!({"place_id": place_id})).await;
        assert_eq!(deleted["deleted"], json!(true));
    }
    let deleted_cat = call(
        &owner,
        "delete_category",
        json!({"category_id": category_id}),
    )
    .await;
    assert_eq!(deleted_cat["deleted"], json!(true));

    let trips_left = call(
        &owner,
        "list_trips",
        json!({"name_contains": &prefix, "include_archived": true}),
    )
    .await;
    assert_eq!(trips_left["total"], json!(0));
    let places_left = call(
        &owner,
        "list_places",
        json!({"name_contains": &prefix, "limit": 100}),
    )
    .await;
    assert_eq!(places_left["total"], json!(0));
    let cats_left = call(
        &owner,
        "list_categories",
        json!({"name_contains": &prefix, "limit": 100}),
    )
    .await;
    assert_eq!(cats_left["total"], json!(0));

    println!(
        "live P4-5: complete lifecycle PASS; PR329 place/item titled-link create/update/duplicate PASS; archived restrictions + unarchive PASS; permission errors PASS; collaboration/share PASS; read-only mode PASS; cleanup PASS"
    );

    owner.cancel().await.unwrap();
    friend.cancel().await.unwrap();
    let _ = owner_task.await;
    let _ = friend_task.await;
}
