//! Unit tests for `trip::query`.

use super::*;
use crate::tools::views::{DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Record {
    id: i64,
    name: String,
    active: bool,
}

fn records() -> Vec<Record> {
    (1..=25)
        .map(|id| Record {
            id,
            name: format!("Item {id:02}"),
            active: id % 2 == 0,
        })
        .collect()
}

#[test]
fn filtering_happens_before_paging_and_totals_reflect_filtered_set() {
    let filtered: Vec<Record> = records()
        .into_iter()
        .filter(|r| contains_ci(&r.name, "item") && r.active)
        .collect();
    let page = Page::from_filtered(filtered, 2, 5);
    assert_eq!(page.total, 12);
    assert_eq!(page.limit, 5);
    assert_eq!(page.offset, 2);
    assert_eq!(
        page.items.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![6, 8, 10, 12, 14]
    );
    assert!(page.has_more);
}

#[test]
fn has_more_is_false_at_end_and_when_offset_past_end() {
    let items: Vec<i64> = (0..7).collect();
    let first = Page::from_filtered(items.clone(), 0, 3);
    assert!(first.has_more);
    let last = Page::from_filtered(items.clone(), 6, 3);
    assert_eq!(last.items, vec![6]);
    assert!(!last.has_more);
    assert_eq!(last.total, 7);

    let exact = Page::from_filtered(items.clone(), 3, 4);
    assert_eq!(exact.items.len(), 4);
    assert!(!exact.has_more);

    let past = Page::from_filtered(items, 100, 3);
    assert_eq!(past.items, Vec::<i64>::new());
    assert!(!past.has_more);
    assert_eq!(past.total, 7);
}

#[test]
fn resolve_limit_uses_default_accepts_zero_and_rejects_excess() {
    assert_eq!(
        resolve_limit(None, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT).unwrap(),
        20
    );
    assert_eq!(resolve_limit(Some(7), 20, 500).unwrap(), 7);
    assert_eq!(resolve_limit(Some(500), 20, 500).unwrap(), 500);
    assert_eq!(resolve_limit(Some(0), 20, 500).unwrap(), 0);
    assert_eq!(
        resolve_limit(Some(501), 20, 500).unwrap_err(),
        QueryError::LimitExceeded {
            limit: 501,
            max: 500
        }
    );
}

#[test]
fn zero_limit_is_a_count_only_page() {
    let items: Vec<i64> = (0..7).collect();
    let page = Page::from_filtered(items.clone(), 0, 0);
    assert_eq!(page.items, Vec::<i64>::new());
    assert_eq!(page.total, 7);
    assert_eq!(page.offset, 0);
    assert_eq!(page.limit, 0);
    assert!(page.has_more);

    let empty = Page::from_filtered(Vec::<i64>::new(), 0, 0);
    assert_eq!(empty.total, 0);
    assert!(!empty.has_more);

    let offset = Page::from_filtered(items, 3, 0);
    assert_eq!(offset.items, Vec::<i64>::new());
    assert_eq!(offset.total, 7);
    assert!(offset.has_more);

    let past = Page::from_filtered((0..7).collect::<Vec<_>>(), 7, 0);
    assert!(!past.has_more);

    let value = serde_json::to_value(Page::from_filtered(vec![1, 2, 3], 0, 0)).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "items": [],
            "total": 3,
            "offset": 0,
            "limit": 0,
            "has_more": true
        })
    );
}

#[test]
fn case_insensitive_text_matching() {
    assert!(contains_ci("Kyoto Station", "station"));
    assert!(contains_ci("Kyoto Station", "KYOTO"));
    assert!(contains_ci("anything", ""));
    assert!(!contains_ci("Kyoto Station", "Osaka"));
    assert!(matches_any_ci(["Alpha", "Beta"], "bet"));
    assert!(!matches_any_ci(["Alpha", ""], "gamma"));
    assert!(matches_any_ci(["Alpha", "Beta"], ""));
}

#[test]
fn id_range_validation_and_inclusive_membership() {
    assert!(validate_id_range(None, None).is_ok());
    assert!(validate_id_range(Some(5), None).is_ok());
    assert!(validate_id_range(None, Some(5)).is_ok());
    assert!(validate_id_range(Some(5), Some(5)).is_ok());
    let err = validate_id_range(Some(9), Some(3)).unwrap_err();
    assert_eq!(err, QueryError::InvalidIdRange { min: 9, max: 3 });
    assert!(err.to_string().contains("id_min (9)"));
    assert!(id_in_range(5, Some(5), Some(5)));
    assert!(id_in_range(5, Some(1), None));
    assert!(id_in_range(5, None, Some(5)));
    assert!(!id_in_range(4, Some(5), None));
    assert!(!id_in_range(6, None, Some(5)));
}

#[test]
fn sort_helper_is_deterministic_and_preserves_ties() {
    let mut items = vec![
        Record {
            id: 3,
            name: "b".into(),
            active: true,
        },
        Record {
            id: 1,
            name: "a".into(),
            active: true,
        },
        Record {
            id: 2,
            name: "a".into(),
            active: true,
        },
    ];
    sort_by_key_stable(&mut items, |r| (r.name.clone(), r.id));
    assert_eq!(
        items.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );

    let mut ties = vec![
        Record {
            id: 10,
            name: "same".into(),
            active: true,
        },
        Record {
            id: 4,
            name: "same".into(),
            active: true,
        },
        Record {
            id: 7,
            name: "same".into(),
            active: true,
        },
    ];
    sort_by_key_stable(&mut ties, |r| r.name.clone());
    assert_eq!(
        ties.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![10, 4, 7]
    );
}

#[test]
fn page_serializes_contract_fields() {
    let page = Page::from_filtered(vec![1, 2, 3], 0, 2);
    let value = serde_json::to_value(page).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "items": [1, 2],
            "total": 3,
            "offset": 0,
            "limit": 2,
            "has_more": true
        })
    );
}
