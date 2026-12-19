//! Unit tests for `tools::places`.

use super::*;

fn fixture_places() -> Vec<PlaceWire> {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/places.json")).unwrap();
    serde_json::from_value(fixture["list"].clone()).unwrap()
}

fn fixture_detail_place() -> PlaceWire {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/places.json")).unwrap();
    serde_json::from_value(fixture["detail_with_gpx"].clone()).unwrap()
}

fn input() -> ListPlacesInput {
    ListPlacesInput {
        trip_id: None,
        name_contains: None,
        category_ids: None,
        favorite: None,
        visited: None,
        ids: None,
        id_min: None,
        id_max: None,
        offset: None,
        limit: None,
    }
}

#[test]
fn list_places_filters_sorts_pages_and_hides_detail() {
    let page = project_places(fixture_places(), None, &input()).unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(
        page.items.iter().map(|p| p.id).collect::<Vec<_>>(),
        vec![403, 401]
    );
    let text = serde_json::to_string(&page).unwrap();
    assert!(!text.contains("Synthetic place description"));
    assert!(!text.contains("example-place"));
    assert!(!text.contains("gpx"));

    let mut filter = input();
    filter.name_contains = Some("museum".into());
    let page = project_places(fixture_places(), None, &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 401);

    let mut filter = input();
    filter.category_ids = Some(vec![502]);
    let page = project_places(fixture_places(), None, &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 403);
    assert_eq!(page.items[0].category_name, "Synthetic Food");

    let mut filter = input();
    filter.favorite = Some(true);
    filter.visited = Some(true);
    let page = project_places(fixture_places(), None, &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 401);

    let mut filter = input();
    filter.ids = Some(vec![403]);
    filter.id_min = Some(400);
    filter.id_max = Some(403);
    filter.offset = Some(0);
    filter.limit = Some(1);
    let page = project_places(fixture_places(), None, &filter).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, 403);

    let mut filter = input();
    filter.id_min = Some(50);
    filter.id_max = Some(10);
    assert!(matches!(
        project_places(fixture_places(), None, &filter),
        Err(QueryError::InvalidIdRange { .. })
    ));
}

#[test]
fn trip_scoped_places_are_strict_subset_of_global_places() {
    let trip: TripDetailWire =
        serde_json::from_str(include_str!("../../../tests/fixtures/trip_detail.json")).unwrap();
    let global = project_places(fixture_places(), None, &input()).unwrap();
    let scoped = project_places(fixture_places(), Some(trip), &input()).unwrap();
    assert_eq!(scoped.total, 1);
    assert_eq!(scoped.items[0].id, 401);
    let global_ids: HashSet<i64> = global.items.iter().map(|p| p.id).collect();
    assert!(scoped.items.iter().all(|p| global_ids.contains(&p.id)));
    assert!(scoped.total <= global.total);
}

#[test]
fn place_detail_gpx_omitted_by_default_and_links_preserved() {
    let hidden = place_detail(fixture_detail_place(), false);
    let value = serde_json::to_value(&hidden).unwrap();
    assert!(value.get("gpx").is_none());
    assert_eq!(value["description"], "Synthetic place description.");
    assert_eq!(value["links"][0]["title"], "Example Place Info");

    let shown = place_detail(fixture_detail_place(), true);
    let value = serde_json::to_value(&shown).unwrap();
    assert!(value["gpx"].as_str().unwrap().contains("<gpx"));
}
