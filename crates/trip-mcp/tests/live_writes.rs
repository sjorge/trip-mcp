use rmcp::model::CallToolRequestParams;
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

/// Opt-in live write verification for P4-2/P4-3/P4-4 against the disposable
/// TRIP instance. Requires TRIP_API_URL, TRIP_API_TOKEN, TRIP_TEST_USERNAME,
/// TRIP_SECOND_USERNAME, TRIP_SECOND_API_TOKEN. All resources use a unique
/// scratch prefix and are cleaned up at the end.
#[tokio::test]
async fn live_scratch_write_lifecycle_place_links_lists_and_collaboration() {
    let Ok(api_url) = std::env::var("TRIP_API_URL") else {
        eprintln!("skipping live writes test: set TRIP_API_URL/TRIP_API_TOKEN/TRIP_TEST_USERNAME/TRIP_SECOND_*");
        return;
    };
    let Ok(api_token) = std::env::var("TRIP_API_TOKEN") else {
        eprintln!("skipping live writes test: set TRIP_API_URL/TRIP_API_TOKEN/TRIP_TEST_USERNAME/TRIP_SECOND_*");
        return;
    };
    let Ok(owner_username) = std::env::var("TRIP_TEST_USERNAME") else {
        eprintln!("skipping live writes test: set TRIP_API_URL/TRIP_API_TOKEN/TRIP_TEST_USERNAME/TRIP_SECOND_*");
        return;
    };
    let Ok(second_username) = std::env::var("TRIP_SECOND_USERNAME") else {
        eprintln!("skipping live writes test: set TRIP_API_URL/TRIP_API_TOKEN/TRIP_TEST_USERNAME/TRIP_SECOND_*");
        return;
    };
    let Ok(second_token) = std::env::var("TRIP_SECOND_API_TOKEN") else {
        eprintln!("skipping live writes test: set TRIP_API_URL/TRIP_API_TOKEN/TRIP_TEST_USERNAME/TRIP_SECOND_*");
        return;
    };

    let owner_config = live_config(&api_token, &api_url);
    let friend_config = live_config(&second_token, &api_url);
    let (owner, owner_task) = connect(&owner_config).await;
    let (friend, friend_task) = connect(&friend_config).await;

    let suffix = format!(
        "{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
            % 0xffff_ffff
    );
    let prefix = format!("P4-8-{suffix}");

    // --- P4-3: category + place CRUD and titled-link round trip ---
    let category = call(
        &owner,
        "create_category",
        json!({"name": format!("{prefix}-cat"), "color": "#112233"}),
    )
    .await;
    let category_id = category["id"].as_i64().unwrap();

    expect_error_code(
        &owner,
        "create_place",
        json!({
            "name": format!("{prefix}-bad"),
            "lat": 1.0,
            "lng": 2.0,
            "place": "Nowhere",
            "category_id": category_id,
            "image_url": "data:image/png;base64,AAAA"
        }),
        "invalid_input",
    )
    .await;

    let place = call(
        &owner,
        "create_place",
        json!({
            "name": format!("{prefix}-place"),
            "lat": 34.6937,
            "lng": 135.5023,
            "place": "Osaka",
            "category_id": category_id,
            "description": "Synthetic live description",
            "links": [{"url": "https://example.invalid/live-link", "title": "Live Link"}]
        }),
    )
    .await;
    let place_id = place["id"].as_i64().unwrap();
    assert_eq!(place["links"][0]["title"], json!("Live Link"));

    let place = call(
        &owner,
        "update_place",
        json!({
            "place_id": place_id,
            "description": null,
            "links": [{"url": "https://example.invalid/live-link", "title": "Updated Live Link"}]
        }),
    )
    .await;
    assert_eq!(place["description"], Value::Null);
    assert_eq!(place["links"][0]["title"], json!("Updated Live Link"));

    let fetched_places = call(&owner, "get_places", json!({"place_ids": [place_id]})).await;
    assert_eq!(
        fetched_places["places"][0]["links"][0]["title"],
        json!("Updated Live Link")
    );
    assert!(fetched_places["places"][0].get("gpx").is_none());

    // --- P4-2: trip/day/item/booking CRUD ---
    let trip = call(
        &owner,
        "create_trip",
        json!({
            "name": format!("{prefix}-trip"),
            "currency": "EUR",
            "notes": "Synthetic live trip notes",
            "place_ids": [place_id]
        }),
    )
    .await;
    let trip_id = trip["id"].as_i64().unwrap();
    assert_eq!(trip["notes"], json!("Synthetic live trip notes"));
    assert!(trip["places"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"] == json!(place_id)));

    let updated_trip = call(
        &owner,
        "update_trip",
        json!({"trip_id": trip_id, "archival_review": "Reviewed live"}),
    )
    .await;
    assert_eq!(updated_trip["archival_review"], json!("Reviewed live"));

    let day1 = call(
        &owner,
        "create_day",
        json!({
            "trip_id": trip_id,
            "label": "Day 1",
            "date": "2026-04-01",
            "notes": "Day one notes"
        }),
    )
    .await;
    let day1_id = day1["id"].as_i64().unwrap();
    assert_eq!(day1["notes"], json!("Day one notes"));

    let day1_updated = call(
        &owner,
        "update_day",
        json!({"trip_id": trip_id, "day_id": day1_id, "notes": "Updated day one"}),
    )
    .await;
    assert_eq!(day1_updated["label"], json!("Day 1"));
    assert_eq!(day1_updated["notes"], json!("Updated day one"));

    let day2 = call(
        &owner,
        "create_day",
        json!({"trip_id": trip_id, "label": "Day 2", "date": "2026-04-02"}),
    )
    .await;
    let day2_id = day2["id"].as_i64().unwrap();

    let item = call(
        &owner,
        "create_item",
        json!({
            "trip_id": trip_id,
            "day_id": day1_id,
            "text": "Synthetic live item",
            "status": "booked",
            "place": place_id,
            "paid_by": owner_username,
            "links": [{"url": "https://example.invalid/item-link", "title": "Item Link"}]
        }),
    )
    .await;
    let item_id = item["id"].as_i64().unwrap();
    assert_eq!(item["links"][0]["title"], json!("Item Link"));
    assert_eq!(item["place"]["id"], json!(place_id));

    let item = call(
        &owner,
        "update_item",
        json!({
            "trip_id": trip_id,
            "day_id": day1_id,
            "item_id": item_id,
            "text": "Updated live item",
            "comment": null,
            "place": null,
            "paid_by": null,
            "target_day_id": day2_id,
            "links": [{"url": "https://example.invalid/item-link", "title": "Updated Item Link"}]
        }),
    )
    .await;
    assert_eq!(item["day_id"], json!(day2_id));
    assert_eq!(item["place"], Value::Null);
    assert_eq!(item["paid_by"], Value::Null);
    assert_eq!(item["links"][0]["title"], json!("Updated Item Link"));

    let day2_detail = call(
        &owner,
        "get_trip_days",
        json!({"trip_id": trip_id, "day_ids": [day2_id]}),
    )
    .await;
    assert_eq!(
        day2_detail["items"][0]["items"][0]["text"],
        json!("Updated live item")
    );

    let item2 = call(
        &owner,
        "create_item",
        json!({"trip_id": trip_id, "day_id": day1_id, "text": "Temporary item"}),
    )
    .await;
    let item2_id = item2["id"].as_i64().unwrap();
    let deleted = call(
        &owner,
        "delete_item",
        json!({"trip_id": trip_id, "day_id": day1_id, "item_id": item2_id}),
    )
    .await;
    assert_eq!(deleted, json!({"id": item2_id, "deleted": true}));
    let deleted = call(
        &owner,
        "delete_item",
        json!({"trip_id": trip_id, "day_id": day2_id, "item_id": item_id}),
    )
    .await;
    assert_eq!(deleted, json!({"id": item_id, "deleted": true}));

    let booking = call(
        &owner,
        "create_booking",
        json!({
            "trip_id": trip_id,
            "day_id": day1_id,
            "label": "Live Hotel Booking",
            "type": "hotel",
            "reference": "LIVE-REF",
            "notes": "Live booking notes"
        }),
    )
    .await;
    let booking_id = booking["id"].as_i64().unwrap();
    assert_eq!(booking["type"], json!("hotel"));

    let booking = call(
        &owner,
        "update_booking",
        json!({
            "trip_id": trip_id,
            "booking_id": booking_id,
            "notes": null,
            "day_id": day2_id
        }),
    )
    .await;
    assert_eq!(booking["label"], json!("Live Hotel Booking"));
    assert_eq!(booking["day_id"], json!(day2_id));
    assert_eq!(booking["notes"], Value::Null);

    let deleted = call(
        &owner,
        "delete_booking",
        json!({"trip_id": trip_id, "booking_id": booking_id}),
    )
    .await;
    assert_eq!(deleted, json!({"id": booking_id, "deleted": true}));

    // --- P4-4: packing/checklist default vs named live stores ---
    let packing_meta = call(
        &owner,
        "create_packing_list",
        json!({"trip_id": trip_id, "name": format!("{prefix}-packing")}),
    )
    .await;
    let packing_list_id = packing_meta["id"].as_i64().unwrap();
    let renamed = call(
        &owner,
        "rename_packing_list",
        json!({"trip_id": trip_id, "list_id": packing_list_id, "name": format!("{prefix}-packing-2")}),
    )
    .await;
    assert_eq!(renamed["name"], json!(format!("{prefix}-packing-2")));

    let default_entry = call(
        &owner,
        "add_packing_entry",
        json!({"trip_id": trip_id, "text": "Default socks", "category": "clothes"}),
    )
    .await;
    let default_entry_id = default_entry["id"].as_i64().unwrap();
    let named_entry = call(
        &owner,
        "add_packing_entry",
        json!({"trip_id": trip_id, "list_id": packing_list_id, "text": "Named torch", "category": "other", "qt": 2}),
    )
    .await;
    let named_entry_id = named_entry["id"].as_i64().unwrap();

    let default_page = call(&owner, "get_packing_list", json!({"trip_id": trip_id})).await;
    assert!(default_page.to_string().contains("Default socks"));
    assert!(!default_page.to_string().contains("Named torch"));
    let named_page = call(
        &owner,
        "get_packing_list",
        json!({"trip_id": trip_id, "list_id": packing_list_id}),
    )
    .await;
    assert!(named_page.to_string().contains("Named torch"));
    assert!(!named_page.to_string().contains("Default socks"));

    let default_entry = call(
        &owner,
        "update_packing_entry",
        json!({"trip_id": trip_id, "entry_id": default_entry_id, "packed": true}),
    )
    .await;
    assert_eq!(default_entry["packed"], json!(true));
    let named_entry = call(
        &owner,
        "update_packing_entry",
        json!({"trip_id": trip_id, "list_id": packing_list_id, "entry_id": named_entry_id, "qt": 3}),
    )
    .await;
    assert_eq!(named_entry["qt"], json!(3));
    let _ = call(
        &owner,
        "delete_packing_entry",
        json!({"trip_id": trip_id, "entry_id": default_entry_id}),
    )
    .await;
    let _ = call(
        &owner,
        "delete_packing_entry",
        json!({"trip_id": trip_id, "list_id": packing_list_id, "entry_id": named_entry_id}),
    )
    .await;
    let _ = call(
        &owner,
        "delete_packing_list",
        json!({"trip_id": trip_id, "list_id": packing_list_id}),
    )
    .await;

    let checklist_meta = call(
        &owner,
        "create_checklist",
        json!({"trip_id": trip_id, "name": format!("{prefix}-checklist")}),
    )
    .await;
    let checklist_id = checklist_meta["id"].as_i64().unwrap();
    let _ = call(
        &owner,
        "rename_checklist",
        json!({"trip_id": trip_id, "list_id": checklist_id, "name": format!("{prefix}-checklist-2")}),
    )
    .await;
    let check_default = call(
        &owner,
        "add_checklist_entry",
        json!({"trip_id": trip_id, "text": "Default passport"}),
    )
    .await;
    let check_default_id = check_default["id"].as_i64().unwrap();
    let check_named = call(
        &owner,
        "add_checklist_entry",
        json!({"trip_id": trip_id, "list_id": checklist_id, "text": "Named water plants", "notify_dt": "2026-03-31T18:30:00"}),
    )
    .await;
    let check_named_id = check_named["id"].as_i64().unwrap();
    let default_checks = call(&owner, "get_checklist", json!({"trip_id": trip_id})).await;
    assert!(default_checks.to_string().contains("Default passport"));
    assert!(!default_checks.to_string().contains("Named water plants"));
    let named_checks = call(
        &owner,
        "get_checklist",
        json!({"trip_id": trip_id, "list_id": checklist_id}),
    )
    .await;
    assert!(named_checks.to_string().contains("Named water plants"));
    assert!(!named_checks.to_string().contains("Default passport"));
    let _ = call(
        &owner,
        "update_checklist_entry",
        json!({"trip_id": trip_id, "entry_id": check_default_id, "checked": true}),
    )
    .await;
    let _ = call(
        &owner,
        "update_checklist_entry",
        json!({"trip_id": trip_id, "list_id": checklist_id, "entry_id": check_named_id, "notify_dt": null}),
    )
    .await;
    let _ = call(
        &owner,
        "delete_checklist_entry",
        json!({"trip_id": trip_id, "entry_id": check_default_id}),
    )
    .await;
    let _ = call(
        &owner,
        "delete_checklist_entry",
        json!({"trip_id": trip_id, "list_id": checklist_id, "entry_id": check_named_id}),
    )
    .await;
    let _ = call(
        &owner,
        "delete_checklist",
        json!({"trip_id": trip_id, "list_id": checklist_id}),
    )
    .await;

    // --- P4-4: sharing + invitations with second local user ---
    let share = call(
        &owner,
        "share_trip",
        json!({"trip_id": trip_id, "is_full_access": false}),
    )
    .await;
    assert_eq!(share["shared"], json!(true));
    let share_url = share["url"].as_str().expect("share url").to_string();
    let share_read = call(&owner, "get_trip_share", json!({"trip_id": trip_id})).await;
    assert_eq!(share_read["url"], json!(share_url));
    let trip_overview = call(&owner, "get_trip", json!({"trip_id": trip_id})).await;
    assert_eq!(trip_overview["shared"], json!(true));
    assert!(!trip_overview.to_string().contains(&share_url));

    let invited = call(
        &owner,
        "invite_member",
        json!({"trip_id": trip_id, "user": second_username}),
    )
    .await;
    assert_eq!(invited["user"], json!(second_username));
    assert_eq!(invited["joined_at"], Value::Null);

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

    let unshared = call(&owner, "unshare_trip", json!({"trip_id": trip_id})).await;
    assert_eq!(unshared["shared"], json!(false));
    assert_eq!(unshared["url"], Value::Null);

    // decline flow on a separate scratch trip.
    let trip2 = call(
        &owner,
        "create_trip",
        json!({"name": format!("{prefix}-decline")}),
    )
    .await;
    let trip2_id = trip2["id"].as_i64().unwrap();
    let _ = call(
        &owner,
        "invite_member",
        json!({"trip_id": trip2_id, "user": second_username}),
    )
    .await;
    let pending = call(&friend, "list_pending_invitations", json!({})).await;
    assert!(pending["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == json!(trip2_id)));
    let declined = call(&friend, "decline_invitation", json!({"trip_id": trip2_id})).await;
    assert_eq!(declined["status"], json!("declined"));
    let pending = call(&friend, "list_pending_invitations", json!({})).await;
    assert!(!pending["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == json!(trip2_id)));

    // --- Cleanup ---
    let _ = call(&owner, "delete_trip", json!({"trip_id": trip2_id})).await;
    let _ = call(&owner, "delete_trip", json!({"trip_id": trip_id})).await;
    let deleted_place = call(&owner, "delete_place", json!({"place_id": place_id})).await;
    assert_eq!(deleted_place, json!({"id": place_id, "deleted": true}));
    let deleted_category = call(
        &owner,
        "delete_category",
        json!({"category_id": category_id}),
    )
    .await;
    assert_eq!(
        deleted_category,
        json!({"id": category_id, "deleted": true})
    );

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
        "live writes: P4-2/P4-3/P4-4 scratch lifecycle PASS; titled-link round-trip, default/named stores, share + invite/accept/decline PASS; cleanup PASS"
    );

    owner.cancel().await.unwrap();
    friend.cancel().await.unwrap();
    let _ = owner_task.await;
    let _ = friend_task.await;
}
