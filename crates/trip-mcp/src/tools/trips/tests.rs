//! Unit tests for `tools::trips`.

use super::*;

fn fixture_trips() -> Vec<TripListEntryWire> {
    serde_json::from_str(include_str!("../../../tests/fixtures/trip_list.json")).unwrap()
}

fn fixture_detail() -> TripDetailWire {
    serde_json::from_str(include_str!("../../../tests/fixtures/trip_detail.json")).unwrap()
}

fn input() -> ListTripsInput {
    ListTripsInput {
        name_contains: None,
        include_archived: true,
        currency: None,
        ids: None,
        id_min: None,
        id_max: None,
        offset: None,
        limit: None,
    }
}

#[test]
fn list_trips_includes_archived_by_default_and_can_exclude_them() {
    // verify the serde default itself (not just the Rust struct field).
    let default_input: ListTripsInput = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(default_input.include_archived);
    let page = project_trip_list(fixture_trips(), &default_input).unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(
        page.items.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![101, 102]
    );
    assert!(!page.items[0].archived);
    assert_eq!(page.items[0].currency, "EUR");
    assert_eq!(page.items[0].day_count, 2);
    assert_eq!(page.items[0].collaborator_count, 1);
    assert!(page.items[1].archived);

    let exclude_input: ListTripsInput =
        serde_json::from_value(serde_json::json!({"include_archived": false})).unwrap();
    assert!(!exclude_input.include_archived);
    let page = project_trip_list(fixture_trips(), &exclude_input).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, 101);
    assert!(!page.items[0].archived);
}

#[test]
fn list_trips_filters_combine_and_paging_counts_after_filtering() {
    let mut filter = input();
    filter.include_archived = true;
    filter.name_contains = Some("SPRING".into());
    let page = project_trip_list(fixture_trips(), &filter).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, 101);

    let mut currency = input();
    currency.include_archived = true;
    currency.currency = Some("usd".into());
    let page = project_trip_list(fixture_trips(), &currency).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, 102);

    let mut ids = input();
    ids.include_archived = true;
    ids.ids = Some(vec![102, 999]);
    ids.id_min = Some(100);
    ids.id_max = Some(105);
    ids.offset = Some(0);
    ids.limit = Some(1);
    let page = project_trip_list(fixture_trips(), &ids).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, 102);
    assert!(!page.has_more);
}

#[test]
fn list_trips_rejects_invalid_range_and_limit() {
    let mut filter = input();
    filter.id_min = Some(10);
    filter.id_max = Some(5);
    assert!(matches!(
        project_trip_list(fixture_trips(), &filter),
        Err(QueryError::InvalidIdRange { .. })
    ));

    let mut filter = input();
    filter.limit = Some(101);
    assert!(matches!(
        project_trip_list(fixture_trips(), &filter),
        Err(QueryError::LimitExceeded { .. })
    ));
}

#[test]
fn get_trip_projection_is_compact_and_never_leaks_detail_or_share_url() {
    let output = project_trip_detail(fixture_detail());
    let value = serde_json::to_value(&output).unwrap();
    assert_eq!(value["id"], 101);
    assert_eq!(value["notes"], "Synthetic trip notes for fixture tests.");
    assert_eq!(value["currency"], "EUR");
    assert_eq!(value["archived"], false);
    assert_eq!(value["shared"], false);
    assert_eq!(
        value["places"],
        serde_json::json!([{"id": 401, "name": "Synthetic Museum"}, {"id": 402, "name": "Synthetic Park"}])
    );
    assert_eq!(value["days"][0]["id"], 201);
    assert_eq!(value["days"][0]["label"], "Day 1 - Arrival");
    assert_eq!(value["days"][0]["date"], "2026-04-01");
    assert_eq!(value["days"][0]["notes"], "Synthetic day notes.");
    assert_eq!(value["days"][0]["item_count"], 1);
    assert_eq!(value["days"][0]["booking_count"], 1);
    assert_eq!(value["collaborators"].as_array().unwrap().len(), 1);

    let text = serde_json::to_string(&output).unwrap();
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
    ] {
        assert!(
            !text.contains(forbidden),
            "default get_trip output leaked {forbidden:?}: {text}"
        );
    }
}

#[test]
fn get_trip_sorts_dated_days_then_undated_and_places_by_name() {
    let mut detail = fixture_detail();
    detail.days.push(TripDayWire {
        id: 205,
        label: "Undated day".into(),
        dt: None,
        notes: None,
        items: vec![],
        bookings: vec![],
    });
    detail.days.push(TripDayWire {
        id: 203,
        label: "Earlier day".into(),
        dt: Some("2026-03-31".into()),
        notes: None,
        items: vec![],
        bookings: vec![],
    });
    detail.places.push(crate::trip::api::trips::PlaceRefWire {
        id: 400,
        name: "A Synthetic Place".into(),
    });
    let output = project_trip_detail(detail);
    assert_eq!(
        output.days.iter().map(|d| d.id).collect::<Vec<_>>(),
        vec![203, 201, 205]
    );
    assert_eq!(
        output.places.iter().map(|p| p.id).collect::<Vec<_>>(),
        vec![400, 401, 402]
    );
}
