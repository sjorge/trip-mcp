use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tools::views::LinkValue;
use crate::trip::client::TripClient;
use crate::trip::error::TripError;
use crate::trip::patch::Patch;

#[derive(Debug, Clone, Deserialize)]
pub struct CategoryWire {
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub image_id: Option<i64>,
}

/// Wire DTO for `GET /api/places` and `GET /api/places/{place_id}`.
#[derive(Debug, Clone, Deserialize)]
pub struct PlaceWire {
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub lat: f64,
    #[serde(default)]
    pub lng: f64,
    #[serde(default)]
    pub place: String,
    #[serde(default)]
    pub category: Option<CategoryWire>,
    #[serde(default)]
    pub allowdog: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub price: Option<f64>,
    #[serde(default)]
    pub duration: Option<i64>,
    #[serde(default)]
    pub favorite: Option<bool>,
    #[serde(default)]
    pub visited: Option<bool>,
    #[serde(default)]
    pub gpx: Option<String>,
    #[serde(default)]
    pub restroom: Option<bool>,
    #[serde(default)]
    pub links: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub image_id: Option<i64>,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub trip_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderPlaceResultWire {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub place: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lng: Option<f64>,
    #[serde(default)]
    pub price: Option<f64>,
    #[serde(default)]
    pub allowdog: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub restroom: Option<bool>,
    #[serde(default)]
    pub links: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
pub struct PlaceCreateBody {
    pub name: String,
    pub lat: f64,
    pub lng: f64,
    pub place: String,
    pub category_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowdog: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favorite: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visited: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpx: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restroom: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<LinkValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct PlaceUpdateBody {
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub name: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub lat: Patch<f64>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub lng: Patch<f64>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub place: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub category_id: Patch<i64>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub allowdog: Patch<bool>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub description: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub price: Patch<f64>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub duration: Patch<i64>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub favorite: Patch<bool>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub visited: Patch<bool>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub gpx: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub restroom: Patch<bool>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub links: Patch<Vec<LinkValue>>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub image: Patch<String>,
}

impl PlaceUpdateBody {
    pub fn is_empty(&self) -> bool {
        self.name.is_absent()
            && self.lat.is_absent()
            && self.lng.is_absent()
            && self.place.is_absent()
            && self.category_id.is_absent()
            && self.allowdog.is_absent()
            && self.description.is_absent()
            && self.price.is_absent()
            && self.duration.is_absent()
            && self.favorite.is_absent()
            && self.visited.is_absent()
            && self.gpx.is_absent()
            && self.restroom.is_absent()
            && self.links.is_absent()
            && self.image.is_absent()
    }
}

#[derive(Debug, Serialize)]
pub struct CategoryCreateBody {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct CategoryUpdateBody {
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub name: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub color: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub image: Patch<String>,
}

impl CategoryUpdateBody {
    pub fn is_empty(&self) -> bool {
        self.name.is_absent() && self.color.is_absent() && self.image.is_absent()
    }
}

impl TripClient {
    pub async fn create_place(&self, body: &PlaceCreateBody) -> Result<PlaceWire, TripError> {
        self.post_json(&["api", "places"], body).await
    }

    pub async fn update_place(
        &self,
        place_id: i64,
        body: &PlaceUpdateBody,
    ) -> Result<PlaceWire, TripError> {
        let id = place_id.to_string();
        self.put_json(&["api", "places", &id], body).await
    }

    pub async fn delete_place(&self, place_id: i64) -> Result<(), TripError> {
        let id = place_id.to_string();
        self.delete_unit(&["api", "places", &id]).await
    }

    pub async fn create_category(
        &self,
        body: &CategoryCreateBody,
    ) -> Result<CategoryWire, TripError> {
        self.post_json(&["api", "categories"], body).await
    }

    pub async fn update_category(
        &self,
        category_id: i64,
        body: &CategoryUpdateBody,
    ) -> Result<CategoryWire, TripError> {
        let id = category_id.to_string();
        self.put_json(&["api", "categories", &id], body).await
    }

    pub async fn delete_category(&self, category_id: i64) -> Result<(), TripError> {
        let id = category_id.to_string();
        self.delete_unit(&["api", "categories", &id]).await
    }

    pub async fn fetch_places(&self) -> Result<Vec<PlaceWire>, TripError> {
        self.get_json_simple(&["api", "places"]).await
    }

    pub async fn fetch_place(&self, place_id: i64) -> Result<PlaceWire, TripError> {
        let id = place_id.to_string();
        self.get_json_simple(&["api", "places", &id]).await
    }

    pub async fn fetch_categories(&self) -> Result<Vec<CategoryWire>, TripError> {
        self.get_json_simple(&["api", "categories"]).await
    }

    pub async fn search_provider_places(
        &self,
        query: &str,
    ) -> Result<Vec<ProviderPlaceResultWire>, TripError> {
        self.get_json(
            &["api", "completions", "search"],
            &[("q", query.to_string())],
        )
        .await
    }

    pub async fn resolve_provider_places(
        &self,
        queries: &[String],
    ) -> Result<Vec<ProviderPlaceResultWire>, TripError> {
        self.post_json(&["api", "completions", "bulk"], &queries)
            .await
    }
}
