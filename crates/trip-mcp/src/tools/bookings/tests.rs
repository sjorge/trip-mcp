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
    }
}

#[test]
fn flattens_across_days_sorts_and_compacts_attachments() {
    let page = project_bookings(trip_with_bookings(), &input()).unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(
        page.items.iter().map(|b| b.id).collect::<Vec<_>>(),
        vec![601, 602, 603]
    );
    assert_eq!(page.items[0].day_id, 201);
    assert_eq!(page.items[1].day_id, 202);
    assert_eq!(page.items[1].attachments[0].filename, "ticket.pdf");
    let text = serde_json::to_string(&page).unwrap();
    assert!(!text.contains("secret-stored.pdf"));
    assert!(!text.contains("hidden.pdf"));
}

#[test]
fn filters_combine_or_within_field_and_across_fields() {
    let mut filter = input();
    filter.types = Some(vec!["flight".into(), "hotel".into()]);
    let page = project_bookings(trip_with_bookings(), &filter).unwrap();
    assert_eq!(
        page.items.iter().map(|b| b.id).collect::<Vec<_>>(),
        vec![601, 603]
    );

    let mut filter = input();
    filter.day_ids = Some(vec![202]);
    filter.text_contains = Some("window".into());
    let page = project_bookings(trip_with_bookings(), &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 603);

    let mut filter = input();
    filter.day_ids = Some(vec![202]);
    filter.ids = Some(vec![603]);
    filter.id_min = Some(600);
    filter.id_max = Some(603);
    let page = project_bookings(trip_with_bookings(), &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 603);
}

#[test]
fn paging_and_invalid_range() {
    let mut filter = input();
    filter.offset = Some(1);
    filter.limit = Some(1);
    let page = project_bookings(trip_with_bookings(), &filter).unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(page.items[0].id, 602);
    assert!(page.has_more);

    let mut filter = input();
    filter.id_min = Some(5);
    filter.id_max = Some(1);
    assert!(matches!(
        project_bookings(trip_with_bookings(), &filter),
        Err(QueryError::InvalidIdRange { .. })
    ));
}
