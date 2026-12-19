use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tools::registry::{register_tool, ToolContext, ToolError, ToolSpec, TripMcpServer};
use crate::tools::views::{
    DeletedView, LinkValue, DEFAULT_PAGE_LIMIT, MAX_GET_PLACES_IDS, MAX_PAGE_LIMIT,
};
use crate::trip::api::places::{
    CategoryWire, PlaceCreateBody, PlaceUpdateBody, PlaceWire, ProviderPlaceResultWire,
};
use crate::trip::api::trips::TripDetailWire;
use crate::trip::patch::Patch;
use crate::trip::query::{
    contains_ci, id_in_range, resolve_limit, sort_by_key_stable, validate_id_range, Page,
    QueryError,
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListPlacesInput {
    #[serde(default)]
    #[schemars(description = "Optional trip scope: only places linked to this trip")]
    pub trip_id: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Case-insensitive substring match on place name")]
    pub name_contains: Option<String>,

    #[serde(default)]
    #[schemars(description = "Category IDs to include")]
    pub category_ids: Option<Vec<i64>>,

    #[serde(default)]
    #[schemars(description = "Filter by favorite flag")]
    pub favorite: Option<bool>,

    #[serde(default)]
    #[schemars(description = "Filter by visited flag")]
    pub visited: Option<bool>,

    #[serde(default)]
    #[schemars(description = "Exact place IDs to include")]
    pub ids: Option<Vec<i64>>,

    #[serde(default)]
    #[schemars(description = "Inclusive minimum place ID")]
    pub id_min: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Inclusive maximum place ID")]
    pub id_max: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Paging offset (default 0)")]
    pub offset: Option<usize>,

    #[serde(default)]
    #[schemars(description = "Page size (default 20, maximum 100)")]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlaceSummary {
    pub id: i64,
    pub name: String,
    pub place: String,
    pub lat: f64,
    pub lng: f64,
    pub category_id: i64,
    pub category_name: String,
    pub favorite: bool,
    pub visited: bool,
    pub trip_count: usize,
}

fn place_summary(place: PlaceWire) -> PlaceSummary {
    let (category_id, category_name) = place
        .category
        .map(|category| (category.id, category.name))
        .unwrap_or((0, String::new()));
    PlaceSummary {
        id: place.id,
        name: place.name,
        place: place.place,
        lat: place.lat,
        lng: place.lng,
        category_id,
        category_name,
        favorite: place.favorite.unwrap_or(false),
        visited: place.visited.unwrap_or(false),
        trip_count: place.trip_count,
    }
}

fn project_places(
    places: Vec<PlaceWire>,
    trip: Option<TripDetailWire>,
    input: &ListPlacesInput,
) -> Result<Page<PlaceSummary>, QueryError> {
    validate_id_range(input.id_min, input.id_max)?;
    let offset = input.offset.unwrap_or(0);
    let limit = resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)?;
    let scoped_ids: Option<HashSet<i64>> =
        trip.map(|trip| trip.places.into_iter().map(|place| place.id).collect());
    let category_set: Option<HashSet<i64>> = input
        .category_ids
        .as_ref()
        .map(|ids| ids.iter().copied().collect());
    let id_set: Option<HashSet<i64>> = input.ids.as_ref().map(|ids| ids.iter().copied().collect());

    let mut summaries: Vec<PlaceSummary> = places
        .into_iter()
        .filter(|place| {
            if let Some(scoped) = scoped_ids.as_ref() {
                if !scoped.contains(&place.id) {
                    return false;
                }
            }
            if let Some(name) = input.name_contains.as_deref() {
                if !contains_ci(&place.name, name) {
                    return false;
                }
            }
            if let Some(categories) = category_set.as_ref() {
                let category_id = place.category.as_ref().map(|c| c.id);
                if !category_id.is_some_and(|id| categories.contains(&id)) {
                    return false;
                }
            }
            if let Some(favorite) = input.favorite {
                if place.favorite.unwrap_or(false) != favorite {
                    return false;
                }
            }
            if let Some(visited) = input.visited {
                if place.visited.unwrap_or(false) != visited {
                    return false;
                }
            }
            if let Some(ids) = id_set.as_ref() {
                if !ids.contains(&place.id) {
                    return false;
                }
            }
            id_in_range(place.id, input.id_min, input.id_max)
        })
        .map(place_summary)
        .collect();

    sort_by_key_stable(&mut summaries, |place| (place.name.clone(), place.id));
    Ok(Page::from_filtered(summaries, offset, limit))
}

async fn list_places_handler(
    context: Arc<ToolContext>,
    input: ListPlacesInput,
) -> Result<Page<PlaceSummary>, ToolError> {
    validate_id_range(input.id_min, input.id_max)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    let trip = match input.trip_id {
        Some(trip_id) => Some(context.client.fetch_trip(trip_id).await?),
        None => None,
    };
    let places = context.client.fetch_places().await?;
    project_places(places, trip, &input).map_err(|err| ToolError::validation(err.to_string()))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetPlacesInput {
    #[schemars(description = "Place IDs to fetch (maximum 50)")]
    pub place_ids: Vec<i64>,

    #[serde(default)]
    #[schemars(description = "Include raw GPX data (default false)")]
    pub include_gpx: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CategoryView {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub image: Option<String>,
    pub image_id: Option<i64>,
}

impl From<CategoryWire> for CategoryView {
    fn from(category: CategoryWire) -> Self {
        Self {
            id: category.id,
            name: category.name,
            color: category.color.unwrap_or_else(|| "#000000".to_string()),
            image: category.image,
            image_id: category.image_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlaceDetailView {
    pub id: i64,
    pub name: String,
    pub place: String,
    pub lat: f64,
    pub lng: f64,
    pub category: Option<CategoryView>,
    pub allowdog: Option<bool>,
    pub description: Option<String>,
    pub price: Option<f64>,
    pub duration: Option<i64>,
    pub favorite: bool,
    pub visited: bool,
    pub restroom: Option<bool>,
    pub links: Option<Vec<Value>>,
    pub image: Option<String>,
    pub image_id: Option<i64>,
    pub trip_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpx: Option<Option<String>>,
}

pub(crate) fn place_detail(place: PlaceWire, include_gpx: bool) -> PlaceDetailView {
    PlaceDetailView {
        id: place.id,
        name: place.name,
        place: place.place,
        lat: place.lat,
        lng: place.lng,
        category: place.category.map(Into::into),
        allowdog: place.allowdog,
        description: place.description,
        price: place.price,
        duration: place.duration,
        favorite: place.favorite.unwrap_or(false),
        visited: place.visited.unwrap_or(false),
        restroom: place.restroom,
        links: place.links,
        image: place.image,
        image_id: place.image_id,
        trip_count: place.trip_count,
        gpx: if include_gpx { Some(place.gpx) } else { None },
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GetPlacesOutput {
    pub places: Vec<PlaceDetailView>,
}

async fn get_places_handler(
    context: Arc<ToolContext>,
    input: GetPlacesInput,
) -> Result<GetPlacesOutput, ToolError> {
    if input.place_ids.is_empty() {
        return Err(ToolError::validation(
            "place_ids must contain at least one place ID",
        ));
    }
    if input.place_ids.len() > MAX_GET_PLACES_IDS {
        return Err(ToolError::validation(format!(
            "at most {MAX_GET_PLACES_IDS} place IDs are allowed per call"
        )));
    }
    let mut ids = BTreeSet::new();
    for id in input.place_ids {
        ids.insert(id);
    }
    let mut places = Vec::with_capacity(ids.len());
    for id in ids {
        places.push(context.client.fetch_place(id).await?);
    }
    let mut details: Vec<PlaceDetailView> = places
        .into_iter()
        .map(|place| place_detail(place, input.include_gpx))
        .collect();
    sort_by_key_stable(&mut details, |place| (place.name.clone(), place.id));
    Ok(GetPlacesOutput { places: details })
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchPlacesInput {
    #[schemars(description = "Free-text place search query")]
    pub query: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResolvePlacesInput {
    #[schemars(description = "List of text queries to resolve to best provider matches")]
    pub queries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderResultsView {
    pub saved: bool,
    pub results: Vec<ProviderPlaceResultWire>,
}

async fn search_places_handler(
    context: Arc<ToolContext>,
    input: SearchPlacesInput,
) -> Result<ProviderResultsView, ToolError> {
    let query = input.query.trim();
    if query.is_empty() {
        return Err(ToolError::validation("query must not be empty"));
    }
    let results = context.client.search_provider_places(query).await?;
    Ok(ProviderResultsView {
        saved: false,
        results,
    })
}

async fn resolve_places_handler(
    context: Arc<ToolContext>,
    input: ResolvePlacesInput,
) -> Result<ProviderResultsView, ToolError> {
    if input.queries.is_empty() {
        return Err(ToolError::validation(
            "queries must contain at least one query",
        ));
    }
    let results = context
        .client
        .resolve_provider_places(&input.queries)
        .await?;
    Ok(ProviderResultsView {
        saved: false,
        results,
    })
}

pub fn register_read_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::read(
            "list_places",
            "List place summaries with optional trip scope (trip_id limits to places linked to that trip). Supports name, category, favorite, visited, ID/range filters and bounded paging.",
        ),
        list_places_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::read(
            "get_places",
            "Fetch full details for specific place IDs (batch maximum 50). Raw GPX is omitted unless include_gpx=true.",
        ),
        get_places_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::read(
            "search_places",
            "Search the configured map provider for places. Read-only: nothing is saved to TRIP.",
        )
        .with_open_world(true),
        search_places_handler,
    );
    register_tool(
        router,
        ToolSpec::read(
            "resolve_places",
            "Resolve a batch of text queries to best-match map provider places. Read-only: nothing is saved to TRIP.",
        )
        .with_open_world(true),
        resolve_places_handler,
    )
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreatePlaceInput {
    #[schemars(description = "Place name")]
    pub name: String,
    pub lat: f64,
    pub lng: f64,
    #[schemars(description = "Place city/locality")]
    pub place: String,
    pub category_id: i64,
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
    #[schemars(description = "Links as URL strings or {url,title} objects")]
    pub links: Option<Vec<LinkValue>>,
    #[serde(default)]
    #[schemars(description = "Optional image URL passthrough (no file upload)")]
    pub image_url: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdatePlaceInput {
    pub place_id: i64,
    #[serde(default)]
    #[schemars(description = "Name; null rejected")]
    pub name: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Latitude; null rejected")]
    pub lat: Patch<f64>,
    #[serde(default)]
    #[schemars(description = "Longitude; null rejected")]
    pub lng: Patch<f64>,
    #[serde(default)]
    #[schemars(description = "City/locality; null rejected")]
    pub place: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Category ID; null rejected")]
    pub category_id: Patch<i64>,
    #[serde(default)]
    pub allowdog: Patch<bool>,
    #[serde(default)]
    #[schemars(description = "Description; null clears")]
    pub description: Patch<String>,
    #[serde(default)]
    pub price: Patch<f64>,
    #[serde(default)]
    pub duration: Patch<i64>,
    #[serde(default)]
    pub favorite: Patch<bool>,
    #[serde(default)]
    pub visited: Patch<bool>,
    #[serde(default)]
    pub gpx: Patch<String>,
    #[serde(default)]
    pub restroom: Patch<bool>,
    #[serde(default)]
    #[schemars(description = "Links patch (URL strings or {url,title}); null clears")]
    pub links: Patch<Vec<LinkValue>>,
    #[serde(default)]
    #[schemars(description = "Image URL patch; null clears image")]
    pub image_url: Patch<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeletePlaceInput {
    pub place_id: i64,
}

pub(crate) fn validate_image_url(url: &str) -> Result<(), ToolError> {
    if url.starts_with("http://") || url.starts_with("https://") {
        Ok(())
    } else {
        Err(ToolError::validation(
            "image_url must be an http(s) URL (file uploads are not supported)",
        ))
    }
}

async fn create_place_handler(
    context: Arc<ToolContext>,
    input: CreatePlaceInput,
) -> Result<PlaceDetailView, ToolError> {
    if input.name.trim().is_empty() {
        return Err(ToolError::validation("name must not be empty"));
    }
    if let Some(url) = input.image_url.as_deref() {
        validate_image_url(url)?;
    }
    let body = PlaceCreateBody {
        name: input.name,
        lat: input.lat,
        lng: input.lng,
        place: input.place,
        category_id: input.category_id,
        allowdog: input.allowdog,
        description: input.description,
        price: input.price,
        duration: input.duration,
        favorite: input.favorite,
        visited: input.visited,
        gpx: input.gpx,
        restroom: input.restroom,
        links: input.links,
        image: input.image_url,
    };
    let place = context.client.create_place(&body).await?;
    Ok(place_detail(place, false))
}

async fn update_place_handler(
    context: Arc<ToolContext>,
    input: UpdatePlaceInput,
) -> Result<PlaceDetailView, ToolError> {
    for (field, patch) in [
        ("name", input.name.is_null()),
        ("lat", input.lat.is_null()),
        ("lng", input.lng.is_null()),
        ("place", input.place.is_null()),
        ("category_id", input.category_id.is_null()),
    ] {
        if patch {
            return Err(ToolError::rejected_update(format!(
                "{field} cannot be cleared"
            )));
        }
    }
    if let Patch::Value(url) = &input.image_url {
        validate_image_url(url)?;
    }
    let body = PlaceUpdateBody {
        name: input.name,
        lat: input.lat,
        lng: input.lng,
        place: input.place,
        category_id: input.category_id,
        allowdog: input.allowdog,
        description: input.description,
        price: input.price,
        duration: input.duration,
        favorite: input.favorite,
        visited: input.visited,
        gpx: input.gpx,
        restroom: input.restroom,
        links: input.links,
        image: input.image_url,
    };
    if body.is_empty() {
        return Err(ToolError::rejected_update("no update fields provided"));
    }
    let place = context.client.update_place(input.place_id, &body).await?;
    Ok(place_detail(place, false))
}

async fn delete_place_handler(
    context: Arc<ToolContext>,
    input: DeletePlaceInput,
) -> Result<DeletedView, ToolError> {
    context.client.delete_place(input.place_id).await?;
    Ok(DeletedView::new(input.place_id))
}

pub fn register_write_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::write(
            "create_place",
            "Create a place with coordinates, category, optional metadata, links (URL strings or {url,title}), and optional image URL passthrough. Returns the compact place detail.",
        ),
        create_place_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "update_place",
            "Update a place with patch semantics, preserving titled links on round-trip and clearing nullable fields with null. Returns the compact place detail.",
        )
        .with_idempotent(true),
        update_place_handler,
    );
    register_tool(
        router,
        ToolSpec::destructive_write(
            "delete_place",
            "Delete a place. Destructive; relies on host approval.",
        ),
        delete_place_handler,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_places() -> Vec<PlaceWire> {
        let fixture: Value =
            serde_json::from_str(include_str!("../../test/fixtures/places.json")).unwrap();
        serde_json::from_value(fixture["list"].clone()).unwrap()
    }

    fn fixture_detail_place() -> PlaceWire {
        let fixture: Value =
            serde_json::from_str(include_str!("../../test/fixtures/places.json")).unwrap();
        serde_json::from_value(fixture["detail_with_gpx"].clone()).unwrap()
    }

    fn input() -> ListPlacesInput {
        ListPlacesInput {
            trip_id: None,
            name_contains: None,
            category_ids: None,
            favorite: None,
            visited: None,
            ids: None,
            id_min: None,
            id_max: None,
            offset: None,
            limit: None,
        }
    }

    #[test]
    fn list_places_filters_sorts_pages_and_hides_detail() {
        let page = project_places(fixture_places(), None, &input()).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(
            page.items.iter().map(|p| p.id).collect::<Vec<_>>(),
            vec![403, 401]
        );
        let text = serde_json::to_string(&page).unwrap();
        assert!(!text.contains("Synthetic place description"));
        assert!(!text.contains("example-place"));
        assert!(!text.contains("gpx"));

        let mut filter = input();
        filter.name_contains = Some("museum".into());
        let page = project_places(fixture_places(), None, &filter).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 401);

        let mut filter = input();
        filter.category_ids = Some(vec![502]);
        let page = project_places(fixture_places(), None, &filter).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 403);
        assert_eq!(page.items[0].category_name, "Synthetic Food");

        let mut filter = input();
        filter.favorite = Some(true);
        filter.visited = Some(true);
        let page = project_places(fixture_places(), None, &filter).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 401);

        let mut filter = input();
        filter.ids = Some(vec![403]);
        filter.id_min = Some(400);
        filter.id_max = Some(403);
        filter.offset = Some(0);
        filter.limit = Some(1);
        let page = project_places(fixture_places(), None, &filter).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].id, 403);

        let mut filter = input();
        filter.id_min = Some(50);
        filter.id_max = Some(10);
        assert!(matches!(
            project_places(fixture_places(), None, &filter),
            Err(QueryError::InvalidIdRange { .. })
        ));
    }

    #[test]
    fn trip_scoped_places_are_strict_subset_of_global_places() {
        let trip: TripDetailWire =
            serde_json::from_str(include_str!("../../test/fixtures/trip_detail.json")).unwrap();
        let global = project_places(fixture_places(), None, &input()).unwrap();
        let scoped = project_places(fixture_places(), Some(trip), &input()).unwrap();
        assert_eq!(scoped.total, 1);
        assert_eq!(scoped.items[0].id, 401);
        let global_ids: HashSet<i64> = global.items.iter().map(|p| p.id).collect();
        assert!(scoped.items.iter().all(|p| global_ids.contains(&p.id)));
        assert!(scoped.total <= global.total);
    }

    #[test]
    fn place_detail_gpx_omitted_by_default_and_links_preserved() {
        let hidden = place_detail(fixture_detail_place(), false);
        let value = serde_json::to_value(&hidden).unwrap();
        assert!(value.get("gpx").is_none());
        assert_eq!(value["description"], "Synthetic place description.");
        assert_eq!(value["links"][0]["title"], "Example Place Info");

        let shown = place_detail(fixture_detail_place(), true);
        let value = serde_json::to_value(&shown).unwrap();
        assert!(value["gpx"].as_str().unwrap().contains("<gpx"));
    }
}
