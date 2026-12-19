use crate::trip::client::{RawResponse, TripClient};
use crate::trip::error::TripError;

impl TripClient {
    /// Download an existing trip attachment through the read-only TRIP route.
    pub async fn download_trip_attachment(
        &self,
        trip_id: i64,
        attachment_id: i64,
    ) -> Result<RawResponse, TripError> {
        let trip = trip_id.to_string();
        let attachment = attachment_id.to_string();
        self.get_bytes(
            &[
                "api",
                "trips",
                &trip,
                "attachments",
                &attachment,
                "download",
            ],
            &[],
        )
        .await
    }
}
