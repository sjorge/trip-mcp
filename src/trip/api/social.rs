use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::trip::api::trips::TripMemberWire;
use crate::trip::client::TripClient;
use crate::trip::error::TripError;

#[derive(Debug, Clone, Deserialize)]
pub struct BalanceEntryWire {
    #[serde(default)]
    pub balance: f64,
    #[serde(default)]
    pub paid: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ShareDetailsWire {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub is_full_access: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InvitationWire {
    pub id: i64,
    #[serde(default)]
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
    #[serde(default)]
    pub invited_by: Option<String>,
    #[serde(default)]
    pub invited_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ShareCreateBody {
    pub is_full_access: bool,
}

#[derive(Debug, Serialize)]
pub struct TripMemberCreateBody {
    pub user: String,
}

impl TripClient {
    pub async fn share_trip(
        &self,
        trip_id: i64,
        is_full_access: bool,
    ) -> Result<ShareDetailsWire, TripError> {
        let trip = trip_id.to_string();
        self.post_json(
            &["api", "trips", &trip, "share"],
            &ShareCreateBody { is_full_access },
        )
        .await
    }

    pub async fn unshare_trip(&self, trip_id: i64) -> Result<(), TripError> {
        let trip = trip_id.to_string();
        self.delete_unit(&["api", "trips", &trip, "share"]).await
    }

    pub async fn invite_member(
        &self,
        trip_id: i64,
        user: String,
    ) -> Result<TripMemberWire, TripError> {
        let trip = trip_id.to_string();
        self.post_json(
            &["api", "trips", &trip, "members"],
            &TripMemberCreateBody { user },
        )
        .await
    }

    pub async fn accept_invitation(&self, trip_id: i64) -> Result<(), TripError> {
        let trip = trip_id.to_string();
        let _: serde_json::Value = self
            .post_empty(&["api", "trips", &trip, "members", "accept"])
            .await?;
        Ok(())
    }

    pub async fn decline_invitation(&self, trip_id: i64) -> Result<(), TripError> {
        let trip = trip_id.to_string();
        let _: serde_json::Value = self
            .post_empty(&["api", "trips", &trip, "members", "decline"])
            .await?;
        Ok(())
    }

    pub async fn fetch_balance(
        &self,
        trip_id: i64,
    ) -> Result<BTreeMap<String, BalanceEntryWire>, TripError> {
        let id = trip_id.to_string();
        self.get_json_simple(&["api", "trips", &id, "balance"])
            .await
    }

    pub async fn fetch_share_details(&self, trip_id: i64) -> Result<ShareDetailsWire, TripError> {
        let id = trip_id.to_string();
        self.get_json_simple(&["api", "trips", &id, "share"]).await
    }

    pub async fn fetch_pending_invitations(&self) -> Result<Vec<InvitationWire>, TripError> {
        self.get_json_simple(&["api", "trips", "invitations"]).await
    }
}
