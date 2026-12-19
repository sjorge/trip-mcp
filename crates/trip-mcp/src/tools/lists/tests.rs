//! Unit tests for `tools::lists`.

use super::*;
use serde_json::Value;

fn packing_fixture() -> (Vec<PackingEntryWire>, Vec<PackingListWire>) {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/packing.json")).unwrap();
    (
        serde_json::from_value(fixture["default_entries"].clone()).unwrap(),
        serde_json::from_value(fixture["named_lists"].clone()).unwrap(),
    )
}

fn checklist_fixture() -> (Vec<ChecklistEntryWire>, Vec<ChecklistListWire>) {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/checklists.json")).unwrap();
    (
        serde_json::from_value(fixture["default_entries"].clone()).unwrap(),
        serde_json::from_value(fixture["named_lists"].clone()).unwrap(),
    )
}

fn packing_input(list_id: Option<i64>) -> GetPackingListInput {
    GetPackingListInput {
        trip_id: 101,
        list_id,
        text_contains: None,
        only_unpacked: false,
        offset: None,
        limit: None,
    }
}

fn checklist_input(list_id: Option<i64>) -> GetChecklistInput {
    GetChecklistInput {
        trip_id: 101,
        list_id,
        text_contains: None,
        only_unchecked: false,
        offset: None,
        limit: None,
    }
}

#[test]
fn packing_metadata_lists_default_and_named_without_entries() {
    let (default, named) = packing_fixture();
    let page = project_packing_metadata(&default, named);
    assert_eq!(page.total, 3);
    assert_eq!(page.items[0].name, DEFAULT_PACKING_LIST_NAME);
    assert_eq!(page.items[0].id, None);
    assert!(page.items[0].is_default);
    assert_eq!(page.items[0].entry_count, 2);
    let named_names: Vec<&str> = page.items[1..]
        .iter()
        .map(|list| list.name.as_str())
        .collect();
    assert_eq!(
        named_names,
        vec!["Synthetic Cabin List", "Synthetic Daypack List"]
    );
    let text = serde_json::to_string(&page).unwrap();
    assert!(!text.contains("Synthetic rain jacket"));
    assert!(!text.contains("Synthetic flashlight"));
    assert!(!text.contains("\"packed\""));
    assert!(!text.contains("\"qt\""));
}

#[test]
fn checklist_metadata_lists_default_and_named_without_entries() {
    let (default, named) = checklist_fixture();
    let page = project_checklist_metadata(&default, named);
    assert_eq!(page.total, 3);
    assert_eq!(page.items[0].entry_count, 2);
    let text = serde_json::to_string(&page).unwrap();
    assert!(!text.contains("Synthetic passport check"));
    assert!(!text.contains("Synthetic water plants"));
}

#[test]
fn default_and_named_stores_filter_and_page_independently() {
    let (default, named) = packing_fixture();
    let default_page = project_packing_entries(default, &packing_input(None)).unwrap();
    assert_eq!(
        default_page.items.iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![801, 802]
    );
    let named_entries = named.into_iter().find(|list| list.id == 811).unwrap().items;
    let named_page = project_packing_entries(named_entries, &packing_input(Some(811))).unwrap();
    assert_eq!(named_page.total, 1);
    assert_eq!(
        named_page.items[0].text.as_deref(),
        Some("Synthetic flashlight")
    );

    let mut filter = packing_input(None);
    filter.only_unpacked = true;
    let page = project_packing_entries(
        serde_json::from_value(
            serde_json::from_str::<Value>(include_str!("../../../tests/fixtures/packing.json"))
                .unwrap()["default_entries"]
                .clone(),
        )
        .unwrap(),
        &filter,
    )
    .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 801);

    let mut filter = packing_input(None);
    filter.text_contains = Some("CHARGER".into());
    let page = project_packing_entries(
        serde_json::from_value(
            serde_json::from_str::<Value>(include_str!("../../../tests/fixtures/packing.json"))
                .unwrap()["default_entries"]
                .clone(),
        )
        .unwrap(),
        &filter,
    )
    .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 802);

    let (default_checks, _) = checklist_fixture();
    let mut filter = checklist_input(None);
    filter.only_unchecked = true;
    let page = project_checklist_entries(default_checks, &filter).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 832);
}

#[test]
fn empty_stores_are_valid_and_returned_with_zero_entries() {
    let empty_page = project_packing_entries(vec![], &packing_input(None)).unwrap();
    assert_eq!(empty_page.total, 0);
    assert_eq!(empty_page.items, Vec::<PackingEntryView>::new());
    assert!(!empty_page.has_more);
}
