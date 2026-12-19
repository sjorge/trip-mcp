//! Unit tests for `tools::days`.

use super::*;
use crate::trip::api::trips::TripDetailWire;

fn fixture_trip() -> TripDetailWire {
    serde_json::from_str(include_str!("../../../tests/fixtures/trip_detail.json")).unwrap()
}

fn base_input() -> GetTripDaysInput {
    GetTripDaysInput {
        trip_id: 101,
        day_ids: None,
        name_contains: None,
        date_from: None,
        date_to: None,
        day_id_min: None,
        day_id_max: None,
        include_media: false,
        offset: None,
        limit: None,
    }
}

fn sample_days() -> Vec<TripDayWire> {
    let mut days = fixture_trip().days;
    days.push(TripDayWire {
        id: 203,
        label: "Osaka Food Day".into(),
        dt: Some("2026-04-03".into()),
        notes: Some("Synthetic food notes".into()),
        items: vec![],
        bookings: vec![],
    });
    days.push(TripDayWire {
        id: 202,
        label: "Osaka Castle Day".into(),
        dt: Some("2026-04-02".into()),
        notes: None,
        items: vec![],
        bookings: vec![],
    });
    days
}

#[test]
fn requires_selector_and_validates_ranges() {
    let days = sample_days();
    let err = project_days(days.clone(), &base_input()).unwrap_err();
    assert!(matches!(err, QueryError::InvalidSelector(_)));
    assert!(err.to_string().contains("at least one selector"));

    let mut bad_ids = base_input();
    bad_ids.day_ids = Some(vec![]);
    assert!(project_days(days.clone(), &bad_ids).is_err());

    let mut bad_range = base_input();
    bad_range.day_id_min = Some(10);
    bad_range.day_id_max = Some(5);
    assert!(matches!(
        project_days(days.clone(), &bad_range),
        Err(QueryError::InvalidIdRange { .. })
    ));

    let mut bad_dates = base_input();
    bad_dates.date_from = Some("2026-04-05".into());
    bad_dates.date_to = Some("2026-04-01".into());
    assert!(matches!(
        project_days(days.clone(), &bad_dates),
        Err(QueryError::InvalidSelector(_))
    ));

    let mut invalid_date = base_input();
    invalid_date.date_from = Some("04/01/2026".into());
    assert!(matches!(
        project_days(days.clone(), &invalid_date),
        Err(QueryError::InvalidSelector(_))
    ));

    let mut over_limit = base_input();
    over_limit.name_contains = Some("Osaka".into());
    over_limit.limit = Some(26);
    assert!(matches!(
        project_days(days, &over_limit),
        Err(QueryError::LimitExceeded { .. })
    ));
}

#[test]
fn selectors_by_name_ids_dates_and_range_return_same_matching_days() {
    let days = sample_days();
    let mut by_name = base_input();
    by_name.name_contains = Some("osaka".into());
    let page = project_days(days.clone(), &by_name).unwrap();
    assert_eq!(
        page.items.iter().map(|d| d.id).collect::<Vec<_>>(),
        vec![202, 203]
    );
    assert_eq!(page.total, 2);

    let mut by_ids = base_input();
    by_ids.day_ids = Some(vec![203, 202]);
    let page_ids = project_days(days.clone(), &by_ids).unwrap();
    assert_eq!(
        page_ids.items.iter().map(|d| d.id).collect::<Vec<_>>(),
        vec![202, 203]
    );

    let mut by_dates = base_input();
    by_dates.date_from = Some("2026-04-02".into());
    by_dates.date_to = Some("2026-04-03".into());
    let page_dates = project_days(days.clone(), &by_dates).unwrap();
    assert_eq!(
        page_dates.items.iter().map(|d| d.id).collect::<Vec<_>>(),
        vec![202, 203]
    );

    let mut by_id_range = base_input();
    by_id_range.day_id_min = Some(202);
    by_id_range.day_id_max = Some(203);
    let page_range = project_days(days, &by_id_range).unwrap();
    assert_eq!(
        page_range.items.iter().map(|d| d.id).collect::<Vec<_>>(),
        vec![202, 203]
    );

    let mut unmatched = base_input();
    unmatched.name_contains = Some("Kyoto".into());
    let page = project_days(sample_days(), &unmatched).unwrap();
    assert_eq!(page.total, 0);
    assert_eq!(page.items, Vec::<DayDetailView>::new());
}

#[test]
fn days_default_limit_3_max_25_and_paging() {
    let days = sample_days();
    let mut input = base_input();
    input.name_contains = Some("Day".into());
    let page = project_days(days.clone(), &input).unwrap();
    assert_eq!(page.limit, 3);
    assert_eq!(page.total, 3);

    input.limit = Some(10);
    input.offset = Some(1);
    input.limit = Some(1);
    let page = project_days(days, &input).unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 202);
    assert!(page.has_more);
}

#[test]
fn day_detail_keeps_place_reference_and_omits_media_unless_requested() {
    let mut days = sample_days();
    days[0].items[0].image = Some("/api/assets/synthetic.png".into());
    days[0].items[0].images = vec![ImageRefWire {
        id: 1,
        url: "/api/assets/synthetic.png".into(),
    }];
    days[0].items[0].gpx = Some("<gpx/>".into());

    let mut input = base_input();
    input.day_ids = Some(vec![201]);
    let page = project_days(days.clone(), &input).unwrap();
    let value = serde_json::to_value(&page).unwrap();
    let item = &value["items"][0]["items"][0];
    assert_eq!(
        item["place"],
        serde_json::json!({"id": 401, "name": "Synthetic Museum"})
    );
    assert!(item.get("image").is_none());
    assert!(item.get("images").is_none());
    assert!(item.get("gpx").is_none());
    assert!(!value.to_string().contains("Synthetic place description"));
    assert_eq!(value["items"][0]["bookings"][0]["day_id"], 201);
    assert_eq!(
        value["items"][0]["bookings"][0]["attachments"][0]["filename"],
        "example-confirmation.pdf"
    );
    assert!(value["items"][0]["bookings"][0]["attachments"][0]
        .get("stored_filename")
        .is_none());

    input.include_media = true;
    let page = project_days(days, &input).unwrap();
    let value = serde_json::to_value(&page).unwrap();
    let item = &value["items"][0]["items"][0];
    assert_eq!(item["image"], "/api/assets/synthetic.png");
    assert_eq!(item["images"][0]["id"], 1);
    assert_eq!(item["gpx"], "<gpx/>");
}
