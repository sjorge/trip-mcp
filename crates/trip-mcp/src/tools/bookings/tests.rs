//! Unit tests for `tools::bookings`.

use super::*;
use crate::trip::api::bookings::{TripAttachmentWire, TripBookingWire};
use crate::trip::api::trips::TripDayWire;

fn trip_with_bookings() -> TripDetailWire {
    let mut trip: TripDetailWire =
        serde_json::from_str(include_str!("../../../tests/fixtures/trip_detail.json")).unwrap();
    trip.days.push(TripDayWire {
        id: 202,
        label: "Day 2".into(),
        dt: Some("2026-04-02".into()),
        notes: None,
        items: vec![],
        bookings: vec![
            TripBookingWire {
                id: 603,
                day_id: Some(202),
                booking_type: Some("flight".into()),
                label: "Synthetic Flight".into(),
                reference: Some("FLT-1".into()),
                notes: Some("Window seat".into()),
                attachments: vec![],
            },
            TripBookingWire {
                id: 602,
                day_id: Some(202),
                booking_type: Some("train".into()),
                label: "Synthetic Train".into(),
                reference: None,
                notes: None,
                attachments: vec![TripAttachmentWire {
                    id: 705,
                    filename: "ticket.pdf".into(),
                    file_size: 10,
                    stored_filename: "hidden.pdf".into(),
                    uploaded_by: "owner".into(),
                }],
            },
        ],
    });
    trip.days[0].bookings[0].attachments[0].stored_filename = "secret-stored.pdf".into();
    trip
}

fn input() -> ListBookingsInput {
    ListBookingsInput {
        trip_id: 101,
        day_ids: None,
        types: None,
        text_contains: None,
        ids: None,
        id_min: None,
        id_max: None,
        offset: None,
        limit: None,
        aggregate: false,
    }
}

fn trip_with_repeated_booking() -> TripDetailWire {
    let mut trip = trip_with_bookings();
    let mut duplicate = trip.days[0].bookings[0].clone();
    duplicate.id = 604;
    duplicate.day_id = Some(203);
    trip.days.push(TripDayWire {
        id: 203,
        label: "Day 3".into(),
        dt: Some("2026-04-03".into()),
        notes: None,
        items: vec![],
        bookings: vec![duplicate],
    });
    let mut differing = trip.days[0].bookings[0].clone();
    differing.id = 605;
    differing.day_id = Some(203);
    differing.notes = Some("Different synthetic notes".into());
    trip.days[2].bookings.push(differing);
    trip
}

#[test]
fn flattens_across_days_sorts_and_compacts_attachments() {
    let page = project_bookings(trip_with_bookings(), &input()).unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(
        page.items.iter().map(|b| b.rows[0].id).collect::<Vec<_>>(),
        vec![601, 602, 603]
    );
    assert!(page.items.iter().all(|booking| booking.rows.len() == 1));
    assert_eq!(page.items[0].rows[0].day_id, 201);
    assert_eq!(page.items[1].rows[0].day_id, 202);
    assert_eq!(page.items[1].attachments[0].filename, "ticket.pdf");
    let text = serde_json::to_string(&page).unwrap();
    assert!(!text.contains("secret-stored.pdf"));
    assert!(!text.contains("hidden.pdf"));
    assert!(text.contains("\"rows\""));
    assert!(!text.contains("\"day_id\":202,\"id\":602"));
}

#[test]
fn aggregate_defaults_to_true_and_can_be_disabled() {
    let default_input: ListBookingsInput =
        serde_json::from_value(serde_json::json!({"trip_id": 101})).unwrap();
    assert!(default_input.aggregate);
    let disabled: ListBookingsInput = serde_json::from_value(serde_json::json!({
        "trip_id": 101,
        "aggregate": false
    }))
    .unwrap();
    assert!(!disabled.aggregate);
}

#[test]
fn filters_combine_or_within_field_and_across_fields() {
    let mut filter = input();
    filter.types = Some(vec!["flight".into(), "hotel".into()]);
    let page = project_bookings(trip_with_bookings(), &filter).unwrap();
    assert_eq!(
        page.items.iter().map(|b| b.rows[0].id).collect::<Vec<_>>(),
        vec![601, 603]
    );

    let mut filter = input();
    filter.day_ids = Some(vec![202]);
    filter.text_contains = Some("window".into());
    let page = project_bookings(trip_with_bookings(), &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].rows[0].id, 603);

    let mut filter = input();
    filter.day_ids = Some(vec![202]);
    filter.ids = Some(vec![603]);
    filter.id_min = Some(600);
    filter.id_max = Some(603);
    let page = project_bookings(trip_with_bookings(), &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].rows[0].id, 603);
}

#[test]
fn paging_and_invalid_range() {
    let mut filter = input();
    filter.offset = Some(1);
    filter.limit = Some(1);
    let page = project_bookings(trip_with_bookings(), &filter).unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(page.items[0].rows[0].id, 602);
    assert!(page.has_more);

    let mut filter = input();
    filter.id_min = Some(5);
    filter.id_max = Some(1);
    assert!(matches!(
        project_bookings(trip_with_bookings(), &filter),
        Err(QueryError::InvalidIdRange { .. })
    ));
}

#[test]
fn aggregate_groups_rows_matching_all_fields_except_id_and_day() {
    let trip = trip_with_repeated_booking();
    let raw = project_bookings(trip.clone(), &input()).unwrap();
    assert_eq!(raw.total, 5);
    assert!(raw.items.iter().all(|booking| booking.rows.len() == 1));

    let mut filter = input();
    filter.aggregate = true;
    let page = project_bookings(trip.clone(), &filter).unwrap();
    assert_eq!(page.total, 4);
    let hotel = page
        .items
        .iter()
        .find(|booking| {
            booking.booking_type == "hotel"
                && booking.notes.as_deref() == Some("Synthetic booking notes")
        })
        .expect("aggregated hotel group");
    assert_eq!(
        hotel.rows,
        vec![
            BookingRow {
                id: 601,
                day_id: 201
            },
            BookingRow {
                id: 604,
                day_id: 203
            }
        ]
    );
    let differing = page
        .items
        .iter()
        .find(|booking| {
            booking.label == "Synthetic Hotel Booking"
                && booking.notes.as_deref() == Some("Different synthetic notes")
        })
        .expect("differing notes booking stays separate");
    assert_eq!(differing.rows.len(), 1);
    assert_eq!(differing.rows[0].id, 605);

    let mut filtered = input();
    filtered.aggregate = true;
    filtered.day_ids = Some(vec![203]);
    let filtered_page = project_bookings(trip, &filtered).unwrap();
    assert_eq!(filtered_page.total, 2);
    let filtered_hotel = filtered_page
        .items
        .iter()
        .find(|booking| booking.notes.as_deref() == Some("Synthetic booking notes"))
        .expect("filtered hotel group");
    assert_eq!(
        filtered_hotel.rows,
        vec![BookingRow {
            id: 604,
            day_id: 203
        }]
    );

    let mut count_only = input();
    count_only.aggregate = true;
    count_only.limit = Some(0);
    let count_page = project_bookings(trip_with_repeated_booking(), &count_only).unwrap();
    assert_eq!(count_page.total, 4);
    assert!(count_page.items.is_empty());
    assert_eq!(count_page.limit, 0);
    assert!(count_page.has_more);
}
