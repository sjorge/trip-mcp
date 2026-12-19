use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Uniform collection envelope returned by list tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
}

impl<T> Page<T> {
    /// Paginate an already-filtered, already-sorted collection.
    ///
    /// Filtering must happen before calling this so `total` and `has_more`
    /// reflect the filtered set.
    pub fn from_filtered(items: Vec<T>, offset: usize, limit: usize) -> Self {
        let total = items.len();
        let page_items: Vec<T> = items.into_iter().skip(offset).take(limit).collect();
        let returned = page_items.len();
        let has_more = offset.saturating_add(returned) < total;
        Page {
            items: page_items,
            total,
            offset,
            limit,
            has_more,
        }
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum QueryError {
    #[error("invalid ID range: id_min ({min}) must be less than or equal to id_max ({max})")]
    InvalidIdRange { min: i64, max: i64 },

    #[error("limit must be at least 1")]
    ZeroLimit,

    #[error("limit {limit} exceeds maximum {max}")]
    LimitExceeded { limit: usize, max: usize },

    #[error("offset must be non-negative")]
    InvalidOffset,

    #[error("invalid selector: {0}")]
    InvalidSelector(String),
}

/// Resolve an optional requested page limit against defaults/maxima.
///
/// Out-of-range limits are validation errors rather than silent clamping, so
/// results are never silently truncated.
pub fn resolve_limit(
    limit: Option<usize>,
    default_limit: usize,
    max_limit: usize,
) -> Result<usize, QueryError> {
    match limit {
        None => Ok(default_limit),
        Some(0) => Err(QueryError::ZeroLimit),
        Some(limit) if limit > max_limit => Err(QueryError::LimitExceeded {
            limit,
            max: max_limit,
        }),
        Some(limit) => Ok(limit),
    }
}

/// Case-insensitive substring match (empty needle matches everything).
pub fn contains_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// Case-insensitive substring match across any of the supplied text fields.
pub fn matches_any_ci<'a, I>(fields: I, needle: &str) -> bool
where
    I: IntoIterator<Item = &'a str>,
{
    if needle.is_empty() {
        return true;
    }
    fields.into_iter().any(|field| contains_ci(field, needle))
}

/// Validate an inclusive ID range (`id_min`/`id_max` both optional).
pub fn validate_id_range(min: Option<i64>, max: Option<i64>) -> Result<(), QueryError> {
    if let (Some(min), Some(max)) = (min, max) {
        if min > max {
            return Err(QueryError::InvalidIdRange { min, max });
        }
    }
    Ok(())
}

/// Inclusive range test after `validate_id_range` has accepted the bounds.
pub fn id_in_range(id: i64, min: Option<i64>, max: Option<i64>) -> bool {
    min.is_none_or(|min| id >= min) && max.is_none_or(|max| id <= max)
}

/// Stable deterministic sort helper. Callers should include an ID tie-break in
/// the key when the source order is not deterministic; equal keys preserve the
/// input order by design.
pub fn sort_by_key_stable<T, K: Ord>(items: &mut [T], key: impl FnMut(&T) -> K) {
    items.sort_by_key(key);
}

#[cfg(test)]
mod tests {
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
        assert!(past.items.is_empty());
        assert!(!past.has_more);
        assert_eq!(past.total, 7);
    }

    #[test]
    fn resolve_limit_uses_default_and_rejects_zero_or_excess() {
        assert_eq!(
            resolve_limit(None, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT).unwrap(),
            20
        );
        assert_eq!(resolve_limit(Some(7), 20, 100).unwrap(), 7);
        assert_eq!(resolve_limit(Some(100), 20, 100).unwrap(), 100);
        assert_eq!(
            resolve_limit(Some(0), 20, 100).unwrap_err(),
            QueryError::ZeroLimit
        );
        assert_eq!(
            resolve_limit(Some(101), 20, 100).unwrap_err(),
            QueryError::LimitExceeded {
                limit: 101,
                max: 100
            }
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
}
