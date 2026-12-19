//! Unit tests for `tools::items`.

use super::*;
use crate::trip::api::trips::{PlaceRefWire, TripDayWire};

fn sample_trip() -> TripDetailWire {
    let mut trip: TripDetailWire =
        serde_json::from_str(include_str!("../../../tests/fixtures/trip_detail.json")).unwrap();
    trip.days.push(TripDayWire {
        id: 202,
        label: "Day 2".into(),
        dt: Some("2026-04-02".into()),
        notes: None,
        items: vec![
            TripItemWire {
                id: 303,
                time: Some("10:00".into()),
                text: "Synthetic temple walk".into(),
                comment: Some("Bring water".into()),
                lat: None,
                lng: None,
                price: Some(5.0),
                status: Some("pending".into()),
                gpx: None,
                links: None,
                place: Some(PlaceRefWire {
                    id: 402,
                    name: "Synthetic Park".into(),
                }),
                image: None,
                image_id: None,
                images: vec![],
                day_id: Some(202),
                paid_by: Some("friend".into()),
                attachments: vec![],
            },
            TripItemWire {
                id: 302,
                time: None,
                text: "Synthetic lunch idea".into(),
                comment: None,
                lat: None,
                lng: None,
                price: None,
                status: Some("optional".into()),
                gpx: None,
                links: None,
                place: None,
                image: None,
                image_id: None,
                images: vec![],
                day_id: Some(202),
                paid_by: None,
                attachments: vec![],
            },
        ],
        bookings: vec![],
    });
    trip
}

fn input() -> ListTripItemsInput {
    ListTripItemsInput {
        trip_id: 101,
        day_ids: None,
        text_contains: None,
        statuses: None,
        place_id: None,
        paid_by: None,
        ids: None,
        id_min: None,
        id_max: None,
        offset: None,
        limit: None,
    }
}

#[test]
fn cross_day_summaries_sort_and_keep_place_reference_only() {
    let page = project_items(sample_trip(), &input()).unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(
        page.items
            .iter()
            .map(|i| (i.day_id, i.id))
            .collect::<Vec<_>>(),
        vec![(201, 301), (202, 302), (202, 303)]
    );
    assert_eq!(
        page.items[2].place,
        Some(IdName::new(402, "Synthetic Park"))
    );
    let text = serde_json::to_string(&page).unwrap();
    assert!(!text.contains("Synthetic place description"));
    assert!(!text.contains("\"place\":{\"id\":402,\"name\":\"Synthetic Park\",\"lat\""));
}

#[test]
fn all_filters_combine_correctly() {
    let mut filter = input();
    filter.day_ids = Some(vec![202]);
    let page = project_items(sample_trip(), &filter).unwrap();
    assert_eq!(
        page.items.iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![302, 303]
    );

    let mut filter = input();
    filter.text_contains = Some("TEMPLE".into());
    let page = project_items(sample_trip(), &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 303);

    let mut filter = input();
    filter.statuses = Some(vec!["optional".into(), "booked".into()]);
    let page = project_items(sample_trip(), &filter).unwrap();
    assert_eq!(
        page.items.iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![301, 302]
    );

    let mut filter = input();
    filter.place_id = Some(402);
    let page = project_items(sample_trip(), &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 303);

    let mut filter = input();
    filter.paid_by = Some("owner".into());
    let page = project_items(sample_trip(), &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 301);

    let mut filter = input();
    filter.ids = Some(vec![303, 302]);
    filter.id_min = Some(302);
    filter.id_max = Some(303);
    let page = project_items(sample_trip(), &filter).unwrap();
    assert_eq!(
        page.items.iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![302, 303]
    );
}

#[test]
fn paging_and_invalid_ranges() {
    let mut filter = input();
    filter.offset = Some(2);
    filter.limit = Some(2);
    let page = project_items(sample_trip(), &filter).unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 303);
    assert!(!page.has_more);

    let mut filter = input();
    filter.id_min = Some(9);
    filter.id_max = Some(3);
    assert!(matches!(
        project_items(sample_trip(), &filter),
        Err(QueryError::InvalidIdRange { .. })
    ));

    let mut filter = input();
    filter.limit = Some(0);
    let count_only = project_items(sample_trip(), &filter).unwrap();
    assert_eq!(count_only.total, 3);
    assert_eq!(count_only.limit, 0);
    assert!(count_only.items.is_empty());
    assert!(count_only.has_more);
}
