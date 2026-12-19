use serde::{Deserialize, Serialize};

use crate::trip::client::TripClient;
use crate::trip::error::TripError;
use crate::trip::patch::Patch;

/// Attachment metadata as returned by TRIP booking/item rows.
#[derive(Debug, Clone, Deserialize)]
pub struct TripAttachmentWire {
    pub id: i64,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub file_size: i64,
    #[serde(default)]
    pub stored_filename: String,
    #[serde(default)]
    pub uploaded_by: String,
}

/// Booking row nested inside `TripRead.days[].bookings[]`.
#[derive(Debug, Clone, Deserialize)]
pub struct TripBookingWire {
    pub id: i64,
    #[serde(default)]
    pub day_id: Option<i64>,
    #[serde(rename = "type", default)]
    pub booking_type: Option<String>,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub attachments: Vec<TripAttachmentWire>,
}

#[derive(Debug, Serialize)]
pub struct BookingCreateBody {
    #[serde(rename = "type")]
    pub booking_type: String,
    pub label: String,
    pub reference: Option<String>,
    pub notes: Option<String>,
    pub attachment_ids: Vec<i64>,
}

#[derive(Debug, Serialize)]
pub struct BookingUpdateBody {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub booking_type: Option<String>,
    pub label: String,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub reference: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub notes: Patch<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment_ids: Option<Vec<i64>>,
}

impl BookingUpdateBody {
    pub fn is_empty_patches(&self) -> bool {
        self.booking_type.is_none()
            && self.reference.is_absent()
            && self.notes.is_absent()
            && self.day_id.is_none()
            && self.attachment_ids.is_none()
    }
}

impl TripClient {
    pub async fn create_booking(
        &self,
        trip_id: i64,
        day_id: i64,
        body: &BookingCreateBody,
    ) -> Result<TripBookingWire, TripError> {
        let trip = trip_id.to_string();
        let day = day_id.to_string();
        self.post_json(&["api", "trips", &trip, "days", &day, "bookings"], body)
            .await
    }

    pub async fn update_booking(
        &self,
        booking_id: i64,
        body: &BookingUpdateBody,
    ) -> Result<TripBookingWire, TripError> {
        let booking = booking_id.to_string();
        self.put_json(&["api", "bookings", &booking], body).await
    }

    pub async fn delete_booking(&self, booking_id: i64) -> Result<(), TripError> {
        let booking = booking_id.to_string();
        self.delete_unit(&["api", "bookings", &booking]).await
    }
}
