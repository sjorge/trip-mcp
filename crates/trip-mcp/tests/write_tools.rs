mod common;

use rmcp::model::CallToolRequestParams;
use rmcp::{RoleClient, ServiceExt};
use secrecy::SecretString;
use serde_json::{json, Value};

use common::mock_http::{MockReply, MockServer, RecordedRequest};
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
        read_only: false,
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
    F: Fn(&RecordedRequest, usize) -> MockReply + Send + Sync + 'static,
{
    let mock = MockServer::start(handler).await;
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
    assert_eq!(
        result.is_error,
        Some(true),
        "expected tool error: {result:?}"
    );
    result.structured_content.expect("structured error")["error"]["code"]
        .as_str()
        .expect("error code string")
        .to_string()
}

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture file")).unwrap()
}

fn new_requests(mock: &MockServer, before: usize) -> Vec<RecordedRequest> {
    let all = mock.requests();
    all[before..].to_vec()
}

#[tokio::test]
async fn trip_day_item_booking_writes_with_exact_mock_bodies() {
    let detail_fixture = fixture("trip_detail.json");
    let detail_for_get = detail_fixture.clone();
    let detail_for_put = detail_fixture.clone();
    let detail_for_create_day = detail_fixture.clone();
    let (client, server_task, mock) = connect_with_mock(move |req, _| {
        let trip = detail_for_get.clone();
        let trip_put = detail_for_put.clone();
        let day_source = detail_for_create_day["days"][0].clone();
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/trips") => MockReply::json(
                200,
                json!({
                    "id": 101,
                    "name": "Scratch Trip",
                    "archived": false,
                    "currency": "EUR",
                    "notes": null,
                    "archival_review": null,
                    "image": null,
                    "image_id": null,
                    "days": 0,
                    "collaborators": []
                }),
            ),
            ("PUT", "/api/trips/101") => MockReply::json(200, trip_put),
            ("DELETE", "/api/trips/101") => MockReply::json(200, json!({})),
            ("GET", "/api/trips/101") => MockReply::json(200, trip),
            ("POST", "/api/trips/101/days") => {
                let mut day = day_source.clone();
                let body = req.json_body();
                day["label"] = body["label"].clone();
                if let Some(dt) = body.get("dt") {
                    day["dt"] = dt.clone();
                }
                day["notes"] = Value::Null;
                day["items"] = json!([]);
                day["bookings"] = json!([]);
                MockReply::json(200, day)
            }
            ("PUT", "/api/trips/101/days/201") => {
                let mut day = day_source.clone();
                let body = req.json_body();
                day["label"] = body["label"].clone();
                if let Some(dt) = body.get("dt") {
                    day["dt"] = dt.clone();
                }
                if let Some(notes) = body.get("notes") {
                    day["notes"] = notes.clone();
                }
                day["items"] = json!([]);
                day["bookings"] = json!([]);
                MockReply::json(200, day)
            }
            ("DELETE", "/api/trips/101/days/201") => MockReply::json(200, json!({})),
            ("POST", "/api/trips/101/days/201/items") => {
                let mut item = day_source["items"][0].clone();
                let body = req.json_body();
                item["text"] = body["text"].clone();
                if let Some(links) = body.get("links") {
                    item["links"] = links.clone();
                }
                if let Some(place) = body.get("place") {
                    item["place"] = json!({"id": place, "name": "Synthetic Museum"});
                }
                if let Some(paid_by) = body.get("paid_by") {
                    item["paid_by"] = paid_by.clone();
                }
                item["day_id"] = json!(201);
                MockReply::json(200, item)
            }
            ("PUT", "/api/trips/101/days/201/items/301") => {
                let mut item = day_source["items"][0].clone();
                let body = req.json_body();
                for key in ["text", "links", "paid_by", "comment", "time", "price"] {
                    if let Some(value) = body.get(key) {
                        item[key] = value.clone();
                    }
                }
                if let Some(place) = body.get("place") {
                    item["place"] = if place.is_null() {
                        Value::Null
                    } else {
                        json!({"id": place, "name": "Synthetic Museum"})
                    };
                }
                if let Some(day_id) = body.get("day_id") {
                    item["day_id"] = day_id.clone();
                }
                if let Some(attachments) = body.get("attachment_ids") {
                    item["attachments"] = if attachments.as_array().is_some_and(Vec::is_empty) {
                        json!([])
                    } else {
                        item["attachments"].clone()
                    };
                }
                MockReply::json(200, item)
            }
            ("DELETE", "/api/trips/101/days/201/items/301") => MockReply::json(200, json!({})),
            ("POST", "/api/trips/101/days/201/bookings") => {
                let mut booking = day_source["bookings"][0].clone();
                let body = req.json_body();
                booking["type"] = body["type"].clone();
                booking["label"] = body["label"].clone();
                booking["reference"] = body["reference"].clone();
                booking["notes"] = body["notes"].clone();
                booking["day_id"] = json!(201);
                MockReply::json(200, booking)
            }
            ("PUT", "/api/bookings/601") => {
                let mut booking = day_source["bookings"][0].clone();
                let body = req.json_body();
                booking["label"] = body["label"].clone();
                if let Some(kind) = body.get("type") {
                    booking["type"] = kind.clone();
                }
                for key in ["reference", "notes", "day_id"] {
                    if let Some(value) = body.get(key) {
                        booking[key] = value.clone();
                    }
                }
                if let Some(attachments) = body.get("attachment_ids") {
                    booking["attachments"] = if attachments.as_array().is_some_and(Vec::is_empty) {
                        json!([])
                    } else {
                        booking["attachments"].clone()
                    };
                }
                MockReply::json(200, booking)
            }
            ("DELETE", "/api/bookings/601") => MockReply::text(200, "null"),
            _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
        }
    })
    .await;

    // create_trip transparently applies fields the backend create route ignores.
    let before = mock.request_count();
    let created = structured(
        call(
            &client,
            "create_trip",
            json!({
                "name": "Scratch Trip",
                "currency": "EUR",
                "notes": "Trip notes",
                "archival_review": "Reviewed",
                "archived": false,
                "place_ids": [401, 402]
            }),
        )
        .await,
    );
    assert_eq!(created["id"], json!(101));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api/trips");
    assert_eq!(
        requests[0].json_body(),
        json!({"name": "Scratch Trip", "currency": "EUR"})
    );
    assert_eq!(requests[1].method, "PUT");
    assert_eq!(requests[1].path, "/api/trips/101");
    assert_eq!(
        requests[1].json_body(),
        json!({"notes": "Trip notes", "archival_review": "Reviewed", "archived": false})
    );
    assert_eq!(requests[2].method, "PUT");
    assert_eq!(requests[2].path, "/api/trips/101");
    assert_eq!(requests[2].json_body(), json!({"place_ids": [401, 402]}));

    let before = mock.request_count();
    let updated = structured(
        call(
            &client,
            "update_trip",
            json!({"trip_id": 101, "name": "Renamed", "currency": "USD", "notes": null}),
        )
        .await,
    );
    assert_eq!(updated["id"], json!(101));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "PUT");
    assert_eq!(
        requests[0].json_body(),
        json!({"name": "Renamed", "currency": "USD", "notes": null})
    );

    let before = mock.request_count();
    assert_eq!(
        error_code(
            call(
                &client,
                "update_trip",
                json!({"trip_id": 101, "name": null})
            )
            .await
        ),
        "invalid_update"
    );
    assert_eq!(
        error_code(call(&client, "update_trip", json!({"trip_id": 101})).await),
        "invalid_update"
    );
    assert_eq!(new_requests(&mock, before).len(), 0);

    let before = mock.request_count();
    let _ = structured(
        call(
            &client,
            "set_trip_places",
            json!({"trip_id": 101, "place_ids": [401]}),
        )
        .await,
    );
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "PUT");
    assert_eq!(requests[0].path, "/api/trips/101");
    assert_eq!(requests[0].json_body(), json!({"place_ids": [401]}));

    // create_day with notes performs create + hidden-field update.
    let before = mock.request_count();
    let day = structured(
        call(
            &client,
            "create_day",
            json!({"trip_id": 101, "label": "Day 1", "date": "2026-04-01", "notes": "Day notes"}),
        )
        .await,
    );
    assert_eq!(day["id"], json!(201));
    assert_eq!(day["notes"], json!("Day notes"));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api/trips/101/days");
    assert_eq!(
        requests[0].json_body(),
        json!({"label": "Day 1", "dt": "2026-04-01"})
    );
    assert_eq!(requests[1].method, "PUT");
    assert_eq!(requests[1].path, "/api/trips/101/days/201");
    assert_eq!(
        requests[1].json_body(),
        json!({"label": "Day 1", "notes": "Day notes"})
    );

    // update_day preserves the hidden required label by reading the trip.
    let before = mock.request_count();
    let day = structured(
        call(
            &client,
            "update_day",
            json!({"trip_id": 101, "day_id": 201, "notes": "Changed"}),
        )
        .await,
    );
    assert_eq!(day["notes"], json!("Changed"));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/api/trips/101");
    assert_eq!(requests[1].method, "PUT");
    assert_eq!(
        requests[1].json_body(),
        json!({"label": "Day 1 - Arrival", "notes": "Changed"})
    );
    let before = mock.request_count();
    assert_eq!(
        error_code(
            call(
                &client,
                "update_day",
                json!({"trip_id": 101, "day_id": 201, "label": null})
            )
            .await
        ),
        "invalid_update"
    );
    assert_eq!(
        error_code(
            call(
                &client,
                "update_day",
                json!({"trip_id": 101, "day_id": 201, "date": "bad"})
            )
            .await
        ),
        "invalid_input"
    );
    assert_eq!(new_requests(&mock, before).len(), 0);
    let _ = structured(
        call(
            &client,
            "delete_day",
            json!({"trip_id": 101, "day_id": 201}),
        )
        .await,
    );

    // create_item with titled link round-trip and attachment passthrough.
    let before = mock.request_count();
    let item = structured(
        call(
            &client,
            "create_item",
            json!({
                "trip_id": 101,
                "day_id": 201,
                "text": "Synthetic item",
                "time": "09:00",
                "status": "booked",
                "place": 401,
                "paid_by": "owner",
                "attachment_ids": [701],
                "links": [{"url": "https://example.invalid/x", "title": "Titled Link"}]
            }),
        )
        .await,
    );
    assert_eq!(item["id"], json!(301));
    assert_eq!(
        item["place"],
        json!({"id": 401, "name": "Synthetic Museum"})
    );
    assert_eq!(item["links"][0]["title"], json!("Titled Link"));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api/trips/101/days/201/items");
    assert_eq!(
        requests[0].json_body(),
        json!({
            "time": "09:00",
            "text": "Synthetic item",
            "status": "booked",
            "links": [{"url": "https://example.invalid/x", "title": "Titled Link"}],
            "place": 401,
            "paid_by": "owner",
            "attachment_ids": [701]
        })
    );

    let before = mock.request_count();
    assert_eq!(
        error_code(
            call(
                &client,
                "update_item",
                json!({"trip_id": 101, "day_id": 201, "item_id": 301, "text": null})
            )
            .await
        ),
        "invalid_update"
    );
    assert_eq!(
        error_code(
            call(
                &client,
                "update_item",
                json!({"trip_id": 101, "day_id": 201, "item_id": 301})
            )
            .await
        ),
        "invalid_update"
    );
    assert_eq!(new_requests(&mock, before).len(), 0);

    let before = mock.request_count();
    let item = structured(
        call(
            &client,
            "update_item",
            json!({
                "trip_id": 101,
                "day_id": 201,
                "item_id": 301,
                "text": "Updated item",
                "comment": null,
                "place": null,
                "paid_by": null,
                "target_day_id": 912,
                "attachment_ids": [],
                "links": [{"url": "https://example.invalid/x", "title": "Updated Titled"}]
            }),
        )
        .await,
    );
    assert_eq!(item["day_id"], json!(912));
    assert_eq!(item["place"], Value::Null);
    assert_eq!(item["paid_by"], Value::Null);
    assert_eq!(item["links"][0]["title"], json!("Updated Titled"));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "PUT");
    assert_eq!(requests[0].path, "/api/trips/101/days/201/items/301");
    assert_eq!(
        requests[0].json_body(),
        json!({
            "text": "Updated item",
            "comment": null,
            "links": [{"url": "https://example.invalid/x", "title": "Updated Titled"}],
            "place": null,
            "day_id": 912,
            "paid_by": null,
            "attachment_ids": []
        })
    );
    let _ = structured(
        call(
            &client,
            "delete_item",
            json!({"trip_id": 101, "day_id": 201, "item_id": 301}),
        )
        .await,
    );

    // booking writes: hidden label is preserved on update; trip_id verifies membership.
    let before = mock.request_count();
    let booking = structured(
        call(
            &client,
            "create_booking",
            json!({
                "trip_id": 101,
                "day_id": 201,
                "label": "Hotel Booking",
                "type": "hotel",
                "reference": "REF",
                "notes": "Notes",
                "attachment_ids": [701]
            }),
        )
        .await,
    );
    assert_eq!(booking["id"], json!(601));
    assert_eq!(booking["type"], json!("hotel"));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api/trips/101/days/201/bookings");
    assert_eq!(
        requests[0].json_body(),
        json!({
            "type": "hotel",
            "label": "Hotel Booking",
            "reference": "REF",
            "notes": "Notes",
            "attachment_ids": [701]
        })
    );

    let before = mock.request_count();
    assert_eq!(
        error_code(
            call(
                &client,
                "update_booking",
                json!({"trip_id": 101, "booking_id": 601, "label": null})
            )
            .await
        ),
        "invalid_update"
    );
    assert_eq!(new_requests(&mock, before).len(), 0);

    let before = mock.request_count();
    let booking = structured(
        call(
            &client,
            "update_booking",
            json!({
                "trip_id": 101,
                "booking_id": 601,
                "notes": null,
                "day_id": 912,
                "attachment_ids": []
            }),
        )
        .await,
    );
    assert_eq!(booking["day_id"], json!(912));
    assert_eq!(booking["label"], json!("Synthetic Hotel Booking"));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/api/trips/101");
    assert_eq!(requests[1].method, "PUT");
    assert_eq!(requests[1].path, "/api/bookings/601");
    assert_eq!(
        requests[1].json_body(),
        json!({
            "label": "Synthetic Hotel Booking",
            "notes": null,
            "day_id": 912,
            "attachment_ids": []
        })
    );

    let before = mock.request_count();
    assert_eq!(
        error_code(
            call(
                &client,
                "delete_booking",
                json!({"trip_id": 101, "booking_id": 999})
            )
            .await
        ),
        "not_found"
    );
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    let before = mock.request_count();
    let deleted = structured(
        call(
            &client,
            "delete_booking",
            json!({"trip_id": 101, "booking_id": 601}),
        )
        .await,
    );
    assert_eq!(deleted, json!({"id": 601, "deleted": true}));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].method, "DELETE");
    assert_eq!(requests[1].path, "/api/bookings/601");

    let before = mock.request_count();
    let deleted = structured(call(&client, "delete_trip", json!({"trip_id": 101})).await);
    assert_eq!(deleted["deleted"], json!(true));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "DELETE");
    assert_eq!(requests[0].path, "/api/trips/101");

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn place_and_category_writes_with_titled_links_and_cascade_warning() {
    let places_fixture = fixture("places.json");
    let detail = places_fixture["detail_with_gpx"].clone();
    let (client, server_task, mock) = connect_with_mock(move |req, _| {
        let detail = detail.clone();
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/places") => {
                let mut place = detail.clone();
                let body = req.json_body();
                place["name"] = body["name"].clone();
                if let Some(links) = body.get("links") {
                    place["links"] = links.clone();
                }
                place["image"] = body.get("image").cloned().unwrap_or(Value::Null);
                MockReply::json(200, place)
            }
            ("PUT", "/api/places/401") => {
                let mut place = detail.clone();
                let body = req.json_body();
                for key in ["name", "description", "links", "image"] {
                    if let Some(value) = body.get(key) {
                        place[key] = value.clone();
                    }
                }
                MockReply::json(200, place)
            }
            ("DELETE", "/api/places/401") => MockReply::json(200, json!({})),
            ("DELETE", "/api/places/500") => {
                MockReply::text(500, r#"{"detail":"Delete exploded"}"#)
            }
            ("POST", "/api/categories") => {
                let body = req.json_body();
                MockReply::json(
                    200,
                    json!({
                        "id": 501,
                        "name": body["name"],
                        "color": body.get("color").cloned().unwrap_or(json!("#000000")),
                        "image": body.get("image").cloned().unwrap_or(json!("/favicon.png")),
                        "image_id": null
                    }),
                )
            }
            ("PUT", "/api/categories/501") => {
                let body = req.json_body();
                MockReply::json(
                    200,
                    json!({
                        "id": 501,
                        "name": body.get("name").cloned().unwrap_or(json!("Synthetic Culture")),
                        "color": body.get("color").cloned().unwrap_or(json!("#000000")),
                        "image": body.get("image").cloned().unwrap_or(json!("/favicon.png")),
                        "image_id": null
                    }),
                )
            }
            ("DELETE", "/api/categories/501") => MockReply::json(200, json!({})),
            ("DELETE", "/api/categories/500") => {
                MockReply::text(500, r#"{"detail":"Category delete failed"}"#)
            }
            _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
        }
    })
    .await;

    let before = mock.request_count();
    let place = structured(
        call(
            &client,
            "create_place",
            json!({
                "name": "Synthetic Museum",
                "lat": 35.0,
                "lng": 135.0,
                "place": "Example City",
                "category_id": 501,
                "description": "Synthetic place description.",
                "links": [{"url": "https://example.invalid/place", "title": "Example Place"}],
                "image_url": "https://example.invalid/image.png"
            }),
        )
        .await,
    );
    assert_eq!(place["id"], json!(401));
    assert_eq!(place["links"][0]["title"], json!("Example Place"));
    assert!(place.get("gpx").is_none());
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api/places");
    assert_eq!(
        requests[0].json_body(),
        json!({
            "name": "Synthetic Museum",
            "lat": 35.0,
            "lng": 135.0,
            "place": "Example City",
            "category_id": 501,
            "description": "Synthetic place description.",
            "links": [{"url": "https://example.invalid/place", "title": "Example Place"}],
            "image": "https://example.invalid/image.png"
        })
    );

    let before = mock.request_count();
    assert_eq!(
        error_code(
            call(
                &client,
                "create_place",
                json!({
                    "name": "Bad image",
                    "lat": 1.0,
                    "lng": 2.0,
                    "place": "X",
                    "category_id": 501,
                    "image_url": "data:image/png;base64,AAAA"
                }),
            )
            .await,
        ),
        "invalid_input"
    );
    assert_eq!(new_requests(&mock, before).len(), 0);

    let before = mock.request_count();
    let place = structured(
        call(
            &client,
            "update_place",
            json!({
                "place_id": 401,
                "name": "Renamed Museum",
                "description": null,
                "image_url": null,
                "links": [{"url": "https://example.invalid/place", "title": "Updated Titled"}]
            }),
        )
        .await,
    );
    assert_eq!(place["description"], Value::Null);
    assert_eq!(place["links"][0]["title"], json!("Updated Titled"));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "PUT");
    assert_eq!(requests[0].path, "/api/places/401");
    assert_eq!(
        requests[0].json_body(),
        json!({
            "name": "Renamed Museum",
            "description": null,
            "links": [{"url": "https://example.invalid/place", "title": "Updated Titled"}],
            "image": null
        })
    );
    let before = mock.request_count();
    assert_eq!(
        error_code(
            call(
                &client,
                "update_place",
                json!({"place_id": 401, "name": null})
            )
            .await
        ),
        "invalid_update"
    );
    assert_eq!(new_requests(&mock, before).len(), 0);

    let deleted = structured(call(&client, "delete_place", json!({"place_id": 401})).await);
    assert_eq!(deleted, json!({"id": 401, "deleted": true}));
    let failed = call(&client, "delete_place", json!({"place_id": 500})).await;
    assert_eq!(failed.is_error, Some(true));
    assert_eq!(
        failed.structured_content.unwrap()["error"]["code"],
        json!("trip_api_error")
    );

    let before = mock.request_count();
    let category = structured(
        call(
            &client,
            "create_category",
            json!({
                "name": "Synthetic Culture",
                "color": "#112233",
                "image_url": "https://example.invalid/cat.png"
            }),
        )
        .await,
    );
    assert_eq!(
        category,
        json!({"id": 501, "name": "Synthetic Culture", "color": "#112233"})
    );
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].json_body(),
        json!({"name": "Synthetic Culture", "color": "#112233", "image": "https://example.invalid/cat.png"})
    );

    let before = mock.request_count();
    let category = structured(
        call(
            &client,
            "update_category",
            json!({"category_id": 501, "color": null, "image_url": null}),
        )
        .await,
    );
    assert_eq!(category["color"], json!("#000000"));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].json_body(),
        json!({"color": null, "image": null})
    );

    let tools = client.list_tools(None).await.unwrap().tools;
    let delete_category = tools
        .iter()
        .find(|tool| tool.name == "delete_category")
        .unwrap();
    let annotations = delete_category.annotations.as_ref().unwrap();
    assert_eq!(annotations.read_only_hint, Some(false));
    assert_eq!(annotations.destructive_hint, Some(true));
    assert!(delete_category
        .description
        .as_deref()
        .unwrap()
        .contains("all places in this category are also deleted"));

    let deleted = structured(call(&client, "delete_category", json!({"category_id": 501})).await);
    assert_eq!(deleted, json!({"id": 501, "deleted": true}));
    let failed = call(&client, "delete_category", json!({"category_id": 500})).await;
    assert_eq!(failed.is_error, Some(true));

    client.cancel().await.unwrap();
    let _ = server_task.await;
}

#[tokio::test]
async fn packing_checklist_and_social_writes_keep_default_named_stores_independent() {
    let (client, server_task, mock) = connect_with_mock(|req, _| {
        let body = if req.body.is_empty() {
            json!({})
        } else {
            req.json_body()
        };
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/trips/101/packing-lists") => {
                MockReply::json(200, json!({"id": 811, "name": body["name"], "items": []}))
            }
            ("PUT", "/api/trips/101/packing-lists/811") => {
                MockReply::json(200, json!({"id": 811, "name": body["name"], "items": []}))
            }
            ("DELETE", "/api/trips/101/packing-lists/811")
            | ("DELETE", "/api/trips/101/checklists/841") => MockReply::json(200, json!({})),
            ("POST", "/api/trips/101/packing") => MockReply::json(
                200,
                json!({
                    "id": 801,
                    "text": body["text"],
                    "qt": body.get("qt").cloned().unwrap_or(Value::Null),
                    "category": body["category"],
                    "packed": body["packed"]
                }),
            ),
            ("POST", "/api/trips/101/packing-lists/811/items") => MockReply::json(
                200,
                json!({
                    "id": 821,
                    "text": body["text"],
                    "qt": body.get("qt").cloned().unwrap_or(Value::Null),
                    "category": body["category"],
                    "packed": body["packed"]
                }),
            ),
            ("PUT", "/api/trips/101/packing/801") => MockReply::json(
                200,
                json!({
                    "id": 801,
                    "text": body.get("text").cloned().unwrap_or(json!("Synthetic rain jacket")),
                    "qt": body.get("qt").cloned().unwrap_or(json!(1)),
                    "category": body.get("category").cloned().unwrap_or(json!("clothes")),
                    "packed": body.get("packed").cloned().unwrap_or(json!(true))
                }),
            ),
            ("PUT", "/api/trips/101/packing-lists/811/items/821") => MockReply::json(
                200,
                json!({
                    "id": 821,
                    "text": body.get("text").cloned().unwrap_or(json!("Synthetic flashlight")),
                    "qt": body.get("qt").cloned().unwrap_or(Value::Null),
                    "category": body.get("category").cloned().unwrap_or(json!("other")),
                    "packed": body.get("packed").cloned().unwrap_or(json!(true))
                }),
            ),
            ("DELETE", "/api/trips/101/packing/801")
            | ("DELETE", "/api/trips/101/packing-lists/811/items/821")
            | ("DELETE", "/api/trips/101/checklist/831")
            | ("DELETE", "/api/trips/101/checklists/841/items/851") => {
                MockReply::json(200, json!({}))
            }
            ("POST", "/api/trips/101/checklists") => {
                MockReply::json(200, json!({"id": 841, "name": body["name"], "items": []}))
            }
            ("PUT", "/api/trips/101/checklists/841") => {
                MockReply::json(200, json!({"id": 841, "name": body["name"], "items": []}))
            }
            ("POST", "/api/trips/101/checklist") => MockReply::json(
                200,
                json!({
                    "id": 831,
                    "text": body["text"],
                    "checked": body["checked"],
                    "notify_dt": body.get("notify_dt").cloned().unwrap_or(Value::Null)
                }),
            ),
            ("POST", "/api/trips/101/checklists/841/items") => MockReply::json(
                200,
                json!({
                    "id": 851,
                    "text": body["text"],
                    "checked": body["checked"],
                    "notify_dt": body.get("notify_dt").cloned().unwrap_or(Value::Null)
                }),
            ),
            ("PUT", "/api/trips/101/checklist/831") => MockReply::json(
                200,
                json!({
                    "id": 831,
                    "text": body.get("text").cloned().unwrap_or(json!("Synthetic passport check")),
                    "checked": body.get("checked").cloned().unwrap_or(json!(true)),
                    "notify_dt": body.get("notify_dt").cloned().unwrap_or(Value::Null)
                }),
            ),
            ("PUT", "/api/trips/101/checklists/841/items/851") => MockReply::json(
                200,
                json!({
                    "id": 851,
                    "text": body.get("text").cloned().unwrap_or(json!("Synthetic water plants")),
                    "checked": body.get("checked").cloned().unwrap_or(json!(true)),
                    "notify_dt": body.get("notify_dt").cloned().unwrap_or(Value::Null)
                }),
            ),
            ("POST", "/api/trips/101/share") => MockReply::json(
                200,
                json!({"url": "/s/t/synthetic-token", "is_full_access": body["is_full_access"]}),
            ),
            ("DELETE", "/api/trips/101/share") => MockReply::json(200, json!({})),
            ("POST", "/api/trips/101/members") => MockReply::json(
                200,
                json!({
                    "user": body["user"],
                    "invited_by": "owner",
                    "invited_at": "2026-01-02T10:00:00",
                    "joined_at": null
                }),
            ),
            ("POST", "/api/trips/101/members/accept")
            | ("POST", "/api/trips/101/members/decline") => MockReply::json(200, json!({})),
            _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
        }
    })
    .await;

    // named packing list create/rename/delete.
    let before = mock.request_count();
    let meta = structured(
        call(
            &client,
            "create_packing_list",
            json!({"trip_id": 101, "name": "New Packing"}),
        )
        .await,
    );
    assert_eq!(
        meta,
        json!({"id": 811, "name": "New Packing", "is_default": false, "entry_count": 0})
    );
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api/trips/101/packing-lists");
    assert_eq!(requests[0].json_body(), json!({"name": "New Packing"}));
    let _ = structured(
        call(
            &client,
            "rename_packing_list",
            json!({"trip_id": 101, "list_id": 811, "name": "Renamed"}),
        )
        .await,
    );
    let _ = structured(
        call(
            &client,
            "delete_packing_list",
            json!({"trip_id": 101, "list_id": 811}),
        )
        .await,
    );

    // default vs named packing entry routes stay independent.
    let before = mock.request_count();
    let entry = structured(
        call(
            &client,
            "add_packing_entry",
            json!({"trip_id": 101, "text": "Socks", "category": "clothes"}),
        )
        .await,
    );
    assert_eq!(entry["id"], json!(801));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/api/trips/101/packing");
    assert_eq!(
        requests[0].json_body(),
        json!({"text": "Socks", "category": "clothes", "packed": false})
    );

    let before = mock.request_count();
    let entry = structured(
        call(
            &client,
            "add_packing_entry",
            json!({"trip_id": 101, "list_id": 811, "text": "Torch", "category": "other", "qt": 2, "packed": true}),
        )
        .await,
    );
    assert_eq!(entry["id"], json!(821));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/api/trips/101/packing-lists/811/items");
    assert_eq!(
        requests[0].json_body(),
        json!({"text": "Torch", "qt": 2, "category": "other", "packed": true})
    );

    let before = mock.request_count();
    let entry = structured(
        call(
            &client,
            "update_packing_entry",
            json!({"trip_id": 101, "entry_id": 801, "text": "Updated socks", "qt": null, "packed": true}),
        )
        .await,
    );
    assert_eq!(entry["packed"], json!(true));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "PUT");
    assert_eq!(requests[0].path, "/api/trips/101/packing/801");
    assert_eq!(
        requests[0].json_body(),
        json!({"text": "Updated socks", "qt": null, "packed": true})
    );
    let before = mock.request_count();
    assert_eq!(
        error_code(
            call(
                &client,
                "update_packing_entry",
                json!({"trip_id": 101, "entry_id": 801, "text": null})
            )
            .await,
        ),
        "invalid_update"
    );
    assert_eq!(new_requests(&mock, before).len(), 0);
    let before = mock.request_count();
    let _ = structured(
        call(
            &client,
            "update_packing_entry",
            json!({"trip_id": 101, "list_id": 811, "entry_id": 821, "packed": true}),
        )
        .await,
    );
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].path,
        "/api/trips/101/packing-lists/811/items/821"
    );
    assert_eq!(requests[0].json_body(), json!({"packed": true}));
    let _ = structured(
        call(
            &client,
            "delete_packing_entry",
            json!({"trip_id": 101, "entry_id": 801}),
        )
        .await,
    );
    let _ = structured(
        call(
            &client,
            "delete_packing_entry",
            json!({"trip_id": 101, "list_id": 811, "entry_id": 821}),
        )
        .await,
    );

    // checklist default/named routes.
    let meta = structured(
        call(
            &client,
            "create_checklist",
            json!({"trip_id": 101, "name": "Checklist"}),
        )
        .await,
    );
    assert_eq!(meta["id"], json!(841));
    let _ = structured(
        call(
            &client,
            "rename_checklist",
            json!({"trip_id": 101, "list_id": 841, "name": "Renamed Checklist"}),
        )
        .await,
    );
    let before = mock.request_count();
    let entry = structured(
        call(
            &client,
            "add_checklist_entry",
            json!({"trip_id": 101, "text": "Passport", "checked": false}),
        )
        .await,
    );
    assert_eq!(entry["id"], json!(831));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/api/trips/101/checklist");
    assert_eq!(
        requests[0].json_body(),
        json!({"text": "Passport", "checked": false})
    );
    let before = mock.request_count();
    let entry = structured(
        call(
            &client,
            "add_checklist_entry",
            json!({"trip_id": 101, "list_id": 841, "text": "Water plants", "notify_dt": "2026-03-31T18:30:00"}),
        )
        .await,
    );
    assert_eq!(entry["id"], json!(851));
    let requests = new_requests(&mock, before);
    assert_eq!(requests[0].path, "/api/trips/101/checklists/841/items");
    assert_eq!(
        requests[0].json_body(),
        json!({"text": "Water plants", "checked": false, "notify_dt": "2026-03-31T18:30:00"})
    );
    let before = mock.request_count();
    let entry = structured(
        call(
            &client,
            "update_checklist_entry",
            json!({"trip_id": 101, "entry_id": 831, "checked": true, "notify_dt": null}),
        )
        .await,
    );
    assert_eq!(entry["checked"], json!(true));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/api/trips/101/checklist/831");
    assert_eq!(
        requests[0].json_body(),
        json!({"checked": true, "notify_dt": null})
    );
    let before = mock.request_count();
    assert_eq!(
        error_code(
            call(
                &client,
                "update_checklist_entry",
                json!({"trip_id": 101, "entry_id": 831, "text": null})
            )
            .await,
        ),
        "invalid_update"
    );
    assert_eq!(new_requests(&mock, before).len(), 0);
    let before = mock.request_count();
    let _ = structured(
        call(
            &client,
            "update_checklist_entry",
            json!({"trip_id": 101, "list_id": 841, "entry_id": 851, "checked": true}),
        )
        .await,
    );
    assert_eq!(
        new_requests(&mock, before)[0].path,
        "/api/trips/101/checklists/841/items/851"
    );
    let _ = structured(
        call(
            &client,
            "delete_checklist_entry",
            json!({"trip_id": 101, "entry_id": 831}),
        )
        .await,
    );
    let _ = structured(
        call(
            &client,
            "delete_checklist_entry",
            json!({"trip_id": 101, "list_id": 841, "entry_id": 851}),
        )
        .await,
    );
    let _ = structured(
        call(
            &client,
            "delete_checklist",
            json!({"trip_id": 101, "list_id": 841}),
        )
        .await,
    );

    // social writes.
    let before = mock.request_count();
    let share = structured(
        call(
            &client,
            "share_trip",
            json!({"trip_id": 101, "is_full_access": true}),
        )
        .await,
    );
    assert_eq!(
        share,
        json!({"shared": true, "url": "/s/t/synthetic-token", "is_full_access": true})
    );
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api/trips/101/share");
    assert_eq!(requests[0].json_body(), json!({"is_full_access": true}));

    let before = mock.request_count();
    let share = structured(call(&client, "unshare_trip", json!({"trip_id": 101})).await);
    assert_eq!(
        share,
        json!({"shared": false, "url": null, "is_full_access": null})
    );
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "DELETE");
    assert_eq!(requests[0].path, "/api/trips/101/share");

    let before = mock.request_count();
    let member = structured(
        call(
            &client,
            "invite_member",
            json!({"trip_id": 101, "user": "friend"}),
        )
        .await,
    );
    assert_eq!(member["user"], json!("friend"));
    assert_eq!(member["invited_by"], json!("owner"));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api/trips/101/members");
    assert_eq!(requests[0].json_body(), json!({"user": "friend"}));

    let before = mock.request_count();
    let accepted = structured(call(&client, "accept_invitation", json!({"trip_id": 101})).await);
    assert_eq!(accepted, json!({"trip_id": 101, "status": "accepted"}));
    let declined = structured(call(&client, "decline_invitation", json!({"trip_id": 101})).await);
    assert_eq!(declined, json!({"trip_id": 101, "status": "declined"}));
    let requests = new_requests(&mock, before);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].path, "/api/trips/101/members/accept");
    assert_eq!(requests[1].path, "/api/trips/101/members/decline");
    assert!(requests[0].body.is_empty());
    assert!(requests[1].body.is_empty());

    // destructive/non-destructive write annotations on production tool surface.
    let tools = client.list_tools(None).await.unwrap().tools;
    let by_name: std::collections::HashMap<&str, &rmcp::model::Tool> = tools
        .iter()
        .map(|tool| (tool.name.as_ref(), tool))
        .collect();
    for destructive in [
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
    ] {
        let tool = by_name
            .get(destructive)
            .unwrap_or_else(|| panic!("missing {destructive}"));
        let annotations = tool.annotations.as_ref().expect("annotations");
        assert_eq!(annotations.read_only_hint, Some(false), "{destructive}");
        assert_eq!(annotations.destructive_hint, Some(true), "{destructive}");
    }
    for non_destructive in [
        "create_trip",
        "update_trip",
        "set_trip_places",
        "create_day",
        "update_day",
        "create_item",
        "update_item",
        "create_booking",
        "update_booking",
        "create_place",
        "update_place",
        "create_category",
        "update_category",
        "create_packing_list",
        "rename_packing_list",
        "add_packing_entry",
        "update_packing_entry",
        "create_checklist",
        "rename_checklist",
        "add_checklist_entry",
        "update_checklist_entry",
        "share_trip",
        "invite_member",
        "accept_invitation",
    ] {
        let tool = by_name
            .get(non_destructive)
            .unwrap_or_else(|| panic!("missing {non_destructive}"));
        let annotations = tool.annotations.as_ref().expect("annotations");
        assert_eq!(annotations.read_only_hint, Some(false), "{non_destructive}");
        assert_eq!(
            annotations.destructive_hint,
            Some(false),
            "{non_destructive}"
        );
    }

    client.cancel().await.unwrap();
    let _ = server_task.await;
}
