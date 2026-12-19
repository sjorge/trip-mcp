use serde::{Deserialize, Serialize};

use crate::tools::views::LinkValue;
use crate::trip::api::bookings::{TripAttachmentWire, TripBookingWire};
use crate::trip::client::TripClient;
use crate::trip::error::TripError;
use crate::trip::patch::Patch;

/// Wire DTO for `GET /api/trips` (`TripReadBase`).
#[derive(Debug, Clone, Deserialize)]
pub struct TripListEntryWire {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub archived: Option<bool>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub archival_review: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub image_id: Option<i64>,
    #[serde(default)]
    pub days: usize,
    #[serde(default)]
    pub collaborators: Vec<TripMemberWire>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TripMemberWire {
    pub user: String,
    #[serde(default)]
    pub invited_by: Option<String>,
    #[serde(default)]
    pub invited_at: Option<String>,
    #[serde(default)]
    pub joined_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaceRefWire {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImageRefWire {
    pub id: i64,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TripItemWire {
    pub id: i64,
    #[serde(default)]
    pub time: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lng: Option<f64>,
    #[serde(default)]
    pub price: Option<f64>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub gpx: Option<String>,
    #[serde(default)]
    pub links: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    pub place: Option<PlaceRefWire>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub image_id: Option<i64>,
    #[serde(default)]
    pub images: Vec<ImageRefWire>,
    #[serde(default)]
    pub day_id: Option<i64>,
    #[serde(default)]
    pub paid_by: Option<String>,
    #[serde(default)]
    pub attachments: Vec<TripAttachmentWire>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TripDayWire {
    pub id: i64,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub dt: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub items: Vec<TripItemWire>,
    #[serde(default)]
    pub bookings: Vec<TripBookingWire>,
}

/// Wire DTO for `GET /api/trips/{trip_id}` (`TripRead`), ignoring fields that
/// are not part of the MCP projections.
#[derive(Debug, Clone, Deserialize)]
pub struct TripDetailWire {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub archived: Option<bool>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub archival_review: Option<String>,
    #[serde(default)]
    pub days: Vec<TripDayWire>,
    #[serde(default)]
    pub places: Vec<PlaceRefWire>,
    #[serde(default)]
    pub attachments: Vec<TripAttachmentWire>,
    #[serde(default)]
    pub collaborators: Vec<TripMemberWire>,
    #[serde(default)]
    pub shared: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct TripCreateBody {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct TripUpdateBody {
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub name: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub currency: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub archived: Patch<bool>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub notes: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub archival_review: Patch<String>,
}

#[derive(Debug, Serialize)]
pub struct TripPlacesBody {
    pub place_ids: Vec<i64>,
}

#[derive(Debug, Serialize)]
pub struct DayCreateBody {
    pub label: String,
    #[serde(rename = "dt", skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DayUpdateBody {
    pub label: String,
    #[serde(rename = "dt", skip_serializing_if = "Patch::is_absent")]
    pub date: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub notes: Patch<String>,
}

#[derive(Debug, Serialize)]
pub struct ItemCreateBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lat: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lng: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<LinkValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid_by: Option<String>,
    pub attachment_ids: Vec<i64>,
}

#[derive(Debug, Default, Serialize)]
pub struct ItemUpdateBody {
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub time: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub text: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub comment: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub lat: Patch<f64>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub lng: Patch<f64>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub price: Patch<f64>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub status: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub links: Patch<Vec<LinkValue>>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub place: Patch<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_id: Option<i64>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub paid_by: Patch<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment_ids: Option<Vec<i64>>,
}

impl ItemUpdateBody {
    pub fn is_empty(&self) -> bool {
        self.time.is_absent()
            && self.text.is_absent()
            && self.comment.is_absent()
            && self.lat.is_absent()
            && self.lng.is_absent()
            && self.price.is_absent()
            && self.status.is_absent()
            && self.links.is_absent()
            && self.place.is_absent()
            && self.day_id.is_none()
            && self.paid_by.is_absent()
            && self.attachment_ids.is_none()
    }
}

impl TripUpdateBody {
    pub fn is_empty(&self) -> bool {
        self.name.is_absent()
            && self.currency.is_absent()
            && self.archived.is_absent()
            && self.notes.is_absent()
            && self.archival_review.is_absent()
    }
}

impl DayUpdateBody {
    pub fn is_empty_patches(&self) -> bool {
        self.date.is_absent() && self.notes.is_absent()
    }
}

impl TripClient {
    pub async fn fetch_trips(&self) -> Result<Vec<TripListEntryWire>, TripError> {
        self.get_json_simple(&["api", "trips"]).await
    }

    pub async fn fetch_trip(&self, trip_id: i64) -> Result<TripDetailWire, TripError> {
        let id = trip_id.to_string();
        self.get_json_simple(&["api", "trips", &id]).await
    }

    pub async fn create_trip(&self, body: &TripCreateBody) -> Result<TripListEntryWire, TripError> {
        self.post_json(&["api", "trips"], body).await
    }

    pub async fn update_trip(
        &self,
        trip_id: i64,
        body: &TripUpdateBody,
    ) -> Result<TripDetailWire, TripError> {
        let id = trip_id.to_string();
        self.put_json(&["api", "trips", &id], body).await
    }

    pub async fn set_trip_places(
        &self,
        trip_id: i64,
        place_ids: &[i64],
    ) -> Result<TripDetailWire, TripError> {
        let id = trip_id.to_string();
        let body = TripPlacesBody {
            place_ids: place_ids.to_vec(),
        };
        self.put_json(&["api", "trips", &id], &body).await
    }

    pub async fn delete_trip(&self, trip_id: i64) -> Result<(), TripError> {
        let id = trip_id.to_string();
        self.delete_unit(&["api", "trips", &id]).await
    }

    pub async fn create_day(
        &self,
        trip_id: i64,
        body: &DayCreateBody,
    ) -> Result<TripDayWire, TripError> {
        let trip = trip_id.to_string();
        self.post_json(&["api", "trips", &trip, "days"], body).await
    }

    pub async fn update_day(
        &self,
        trip_id: i64,
        day_id: i64,
        body: &DayUpdateBody,
    ) -> Result<TripDayWire, TripError> {
        let trip = trip_id.to_string();
        let day = day_id.to_string();
        self.put_json(&["api", "trips", &trip, "days", &day], body)
            .await
    }

    pub async fn delete_day(&self, trip_id: i64, day_id: i64) -> Result<(), TripError> {
        let trip = trip_id.to_string();
        let day = day_id.to_string();
        self.delete_unit(&["api", "trips", &trip, "days", &day])
            .await
    }

    pub async fn create_item(
        &self,
        trip_id: i64,
        day_id: i64,
        body: &ItemCreateBody,
    ) -> Result<TripItemWire, TripError> {
        let trip = trip_id.to_string();
        let day = day_id.to_string();
        self.post_json(&["api", "trips", &trip, "days", &day, "items"], body)
            .await
    }

    pub async fn update_item(
        &self,
        trip_id: i64,
        day_id: i64,
        item_id: i64,
        body: &ItemUpdateBody,
    ) -> Result<TripItemWire, TripError> {
        let trip = trip_id.to_string();
        let day = day_id.to_string();
        let item = item_id.to_string();
        self.put_json(&["api", "trips", &trip, "days", &day, "items", &item], body)
            .await
    }

    pub async fn delete_item(
        &self,
        trip_id: i64,
        day_id: i64,
        item_id: i64,
    ) -> Result<(), TripError> {
        let trip = trip_id.to_string();
        let day = day_id.to_string();
        let item = item_id.to_string();
        self.delete_unit(&["api", "trips", &trip, "days", &day, "items", &item])
            .await
    }
}
