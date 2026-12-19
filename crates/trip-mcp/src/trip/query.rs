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
mod tests;
