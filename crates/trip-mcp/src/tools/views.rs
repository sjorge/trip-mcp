use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Default page size for collection/list tools.
pub const DEFAULT_PAGE_LIMIT: usize = 20;
/// Maximum page size accepted by collection/list tools.
pub const MAX_PAGE_LIMIT: usize = 500;
/// Default page size for `get_trip_days`.
pub const DEFAULT_TRIP_DAYS_LIMIT: usize = 3;
/// Maximum page size for `get_trip_days`.
pub const MAX_TRIP_DAYS_LIMIT: usize = 25;
/// Maximum number of place IDs accepted by `get_places`.
pub const MAX_GET_PLACES_IDS: usize = 200;

/// Shared compact `{id, name}` reference used across projections so detail
/// payloads never leak into summaries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IdName {
    pub id: i64,
    pub name: String,
}

impl IdName {
    pub fn new(id: i64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
        }
    }
}

/// Compact attachment metadata exposed in booking/item summaries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentMeta {
    pub id: i64,
    pub filename: String,
    pub file_size: i64,
}

/// Link input/output value. Accepts URL strings or resolved `{url,title}`
/// objects and preserves both shapes on output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum LinkValue {
    Url(String),
    Titled {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
}

/// Compact result returned by delete/revoke operations when no resource view
/// remains to return.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeletedView {
    pub id: i64,
    pub deleted: bool,
}

impl DeletedView {
    pub fn new(id: i64) -> Self {
        Self { id, deleted: true }
    }
}

impl From<crate::trip::api::bookings::TripAttachmentWire> for AttachmentMeta {
    fn from(attachment: crate::trip::api::bookings::TripAttachmentWire) -> Self {
        Self {
            id: attachment.id,
            filename: attachment.filename,
            file_size: attachment.file_size,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_match_product_contract() {
        assert_eq!(DEFAULT_PAGE_LIMIT, 20);
        assert_eq!(MAX_PAGE_LIMIT, 500);
        assert_eq!(DEFAULT_TRIP_DAYS_LIMIT, 3);
        assert_eq!(MAX_TRIP_DAYS_LIMIT, 25);
        assert_eq!(MAX_GET_PLACES_IDS, 200);
    }

    #[test]
    fn id_name_serializes_compact_shape() {
        let reference = IdName::new(42, "Synthetic Place");
        assert_eq!(
            serde_json::to_value(reference).unwrap(),
            serde_json::json!({"id": 42, "name": "Synthetic Place"})
        );
    }
}
