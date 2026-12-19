use std::collections::HashSet;
use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tools::registry::{register_tool, ToolContext, ToolError, ToolSpec, TripMcpServer};
use crate::tools::views::{DeletedView, IdName, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};
use crate::trip::api::trips::{
    TripCreateBody, TripDayWire, TripDetailWire, TripListEntryWire, TripMemberWire, TripUpdateBody,
};
use crate::trip::patch::Patch;
use crate::trip::query::{
    contains_ci, id_in_range, resolve_limit, sort_by_key_stable, validate_id_range, Page,
    QueryError,
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListTripsInput {
    #[serde(default)]
    #[schemars(description = "Case-insensitive substring match on trip name")]
    pub name_contains: Option<String>,

    #[serde(default = "default_include_archived")]
    #[schemars(
        description = "Include archived trips (default true); set false to exclude archived trips"
    )]
    pub include_archived: bool,

    #[serde(default)]
    #[schemars(description = "Currency code to match")]
    pub currency: Option<String>,

    #[serde(default)]
    #[schemars(description = "Exact trip IDs to include")]
    pub ids: Option<Vec<i64>>,

    #[serde(default)]
    #[schemars(description = "Inclusive minimum trip ID")]
    pub id_min: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Inclusive maximum trip ID")]
    pub id_max: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Paging offset (default 0)")]
    pub offset: Option<usize>,

    #[serde(default)]
    #[schemars(description = "Page size (default 20, maximum 500; 0 returns totals only)")]
    pub limit: Option<usize>,
}

fn default_include_archived() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TripSummary {
    pub id: i64,
    pub name: String,
    pub currency: String,
    pub archived: bool,
    pub day_count: usize,
    pub collaborator_count: usize,
}

impl TripSummary {
    fn from_wire(entry: TripListEntryWire) -> Self {
        Self {
            id: entry.id,
            name: entry.name,
            currency: entry.currency.unwrap_or_default(),
            archived: entry.archived.unwrap_or(false),
            day_count: entry.days,
            collaborator_count: entry.collaborators.len(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CollaboratorView {
    pub user: String,
    pub invited_by: Option<String>,
    pub invited_at: Option<String>,
    pub joined_at: Option<String>,
}

impl From<TripMemberWire> for CollaboratorView {
    fn from(member: TripMemberWire) -> Self {
        Self {
            user: member.user,
            invited_by: member.invited_by,
            invited_at: member.invited_at,
            joined_at: member.joined_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DaySummary {
    pub id: i64,
    pub label: String,
    pub date: Option<String>,
    pub notes: Option<String>,
    pub item_count: usize,
    pub booking_count: usize,
}

impl From<TripDayWire> for DaySummary {
    fn from(day: TripDayWire) -> Self {
        Self {
            id: day.id,
            label: day.label,
            date: day.dt,
            notes: day.notes,
            item_count: day.items.len(),
            booking_count: day.bookings.len(),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetTripInput {
    #[schemars(description = "Trip ID")]
    pub trip_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TripDetailView {
    pub id: i64,
    pub name: String,
    pub notes: Option<String>,
    pub currency: String,
    pub archived: bool,
    pub archival_review: Option<String>,
    pub collaborators: Vec<CollaboratorView>,
    pub shared: bool,
    pub places: Vec<IdName>,
    pub days: Vec<DaySummary>,
}

fn project_trip_list(
    trips: Vec<TripListEntryWire>,
    input: &ListTripsInput,
) -> Result<Page<TripSummary>, QueryError> {
    validate_id_range(input.id_min, input.id_max)?;
    let offset = input.offset.unwrap_or(0);
    let limit = resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)?;
    let id_set: Option<HashSet<i64>> = input.ids.as_ref().map(|ids| ids.iter().copied().collect());
    let currency_filter = input
        .currency
        .as_deref()
        .map(|currency| currency.trim().to_lowercase())
        .filter(|currency| !currency.is_empty());

    let mut summaries: Vec<TripSummary> = trips
        .into_iter()
        .filter(|entry| {
            let archived = entry.archived.unwrap_or(false);
            if !input.include_archived && archived {
                return false;
            }
            if let Some(name_filter) = input.name_contains.as_deref() {
                if !contains_ci(&entry.name, name_filter) {
                    return false;
                }
            }
            if let Some(currency) = currency_filter.as_deref() {
                let entry_currency = entry
                    .currency
                    .as_deref()
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();
                if entry_currency != currency {
                    return false;
                }
            }
            if let Some(ids) = id_set.as_ref() {
                if !ids.contains(&entry.id) {
                    return false;
                }
            }
            id_in_range(entry.id, input.id_min, input.id_max)
        })
        .map(TripSummary::from_wire)
        .collect();

    sort_by_key_stable(&mut summaries, |trip| {
        (trip.archived, trip.name.clone(), trip.id)
    });

    Ok(Page::from_filtered(summaries, offset, limit))
}

pub(crate) fn project_trip_detail(wire: TripDetailWire) -> TripDetailView {
    let mut places: Vec<IdName> = wire
        .places
        .into_iter()
        .map(|place| IdName::new(place.id, place.name))
        .collect();
    sort_by_key_stable(&mut places, |place| (place.name.clone(), place.id));

    let mut days: Vec<DaySummary> = wire.days.into_iter().map(DaySummary::from).collect();
    // dated days ascending first, undated days last, ties by id.
    sort_by_key_stable(&mut days, |day| {
        (
            day.date.is_none(),
            day.date.clone().unwrap_or_default(),
            day.id,
        )
    });

    TripDetailView {
        id: wire.id,
        name: wire.name,
        notes: wire.notes,
        currency: wire.currency.unwrap_or_default(),
        archived: wire.archived.unwrap_or(false),
        archival_review: wire.archival_review,
        collaborators: wire.collaborators.into_iter().map(Into::into).collect(),
        shared: wire.shared,
        places,
        days,
    }
}

async fn list_trips_handler(
    context: Arc<ToolContext>,
    input: ListTripsInput,
) -> Result<Page<TripSummary>, ToolError> {
    validate_id_range(input.id_min, input.id_max)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    let trips = context.client.fetch_trips().await?;
    project_trip_list(trips, &input).map_err(|err| ToolError::validation(err.to_string()))
}

async fn get_trip_handler(
    context: Arc<ToolContext>,
    input: GetTripInput,
) -> Result<TripDetailView, ToolError> {
    let wire = context.client.fetch_trip(input.trip_id).await?;
    Ok(project_trip_detail(wire))
}

pub fn register_read_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::read(
            "list_trips",
            "List TRIP trips as compact summaries (id, name, currency, archived, day_count, collaborator_count) with text/currency/ID/range filters and bounded paging. Archived trips are included by default; set include_archived=false to exclude them. total is the count matching applied filters before paging; omit filters to discover the collection-wide total, and use limit=0 for count-only totals with no items.",
        ),
        list_trips_handler,
    );
    register_tool(
        router,
        ToolSpec::read(
            "get_trip",
            "Get a trip overview: notes, currency, archival fields, collaborators, shared flag, linked places as {id,name}, and day summaries with item/booking counts and day IDs. Does not include itinerary items, booking details, place descriptions, packing/checklists, or share URLs; use get_trip_days (passed day IDs from days[].id), list_bookings, list_trip_items, list_trip_attachments for details, and get_trip_share for the share URL.",
        ),
        get_trip_handler,
    )
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateTripInput {
    #[schemars(description = "Trip name")]
    pub name: String,
    #[serde(default)]
    #[schemars(description = "Currency code; omit for the default currency")]
    pub currency: Option<String>,
    #[serde(default)]
    #[schemars(description = "Trip notes")]
    pub notes: Option<String>,
    #[serde(default)]
    #[schemars(description = "Archival review notes")]
    pub archival_review: Option<String>,
    #[serde(default)]
    #[schemars(description = "Whether the trip is archived")]
    pub archived: Option<bool>,
    #[serde(default)]
    #[schemars(description = "Place IDs to link to the trip at creation")]
    pub place_ids: Option<Vec<i64>>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateTripInput {
    pub trip_id: i64,
    #[serde(default)]
    #[schemars(description = "New name; omitted leaves unchanged; null is rejected")]
    pub name: Patch<String>,
    #[serde(default)]
    #[schemars(description = "New currency; null resets to default behavior")]
    pub currency: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Archived flag; null clears")]
    pub archived: Patch<bool>,
    #[serde(default)]
    #[schemars(description = "Trip notes; null clears")]
    pub notes: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Archival review notes; null clears")]
    pub archival_review: Patch<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTripPlacesInput {
    pub trip_id: i64,
    #[schemars(description = "Complete replacement list of linked place IDs (empty clears links)")]
    pub place_ids: Vec<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteTripInput {
    pub trip_id: i64,
}

async fn create_trip_handler(
    context: Arc<ToolContext>,
    input: CreateTripInput,
) -> Result<TripDetailView, ToolError> {
    if input.name.trim().is_empty() {
        return Err(ToolError::validation("name must not be empty"));
    }
    let created = context
        .client
        .create_trip(&TripCreateBody {
            name: input.name,
            currency: input.currency,
        })
        .await?;
    let mut detail: Option<TripDetailWire> = None;
    if input.notes.is_some() || input.archival_review.is_some() || input.archived.is_some() {
        let body = TripUpdateBody {
            archived: input.archived.map_or(Patch::Absent, Patch::value),
            notes: input.notes.map_or(Patch::Absent, Patch::value),
            archival_review: input.archival_review.map_or(Patch::Absent, Patch::value),
            ..TripUpdateBody::default()
        };
        detail = Some(context.client.update_trip(created.id, &body).await?);
    }
    if let Some(place_ids) = input.place_ids {
        detail = Some(
            context
                .client
                .set_trip_places(created.id, &place_ids)
                .await?,
        );
    }
    let detail = match detail {
        Some(detail) => detail,
        None => context.client.fetch_trip(created.id).await?,
    };
    Ok(project_trip_detail(detail))
}

async fn update_trip_handler(
    context: Arc<ToolContext>,
    input: UpdateTripInput,
) -> Result<TripDetailView, ToolError> {
    if matches!(input.name, Patch::Null) {
        return Err(ToolError::rejected_update("name cannot be cleared"));
    }
    let body = TripUpdateBody {
        name: input.name,
        currency: input.currency,
        archived: input.archived,
        notes: input.notes,
        archival_review: input.archival_review,
    };
    if body.is_empty() {
        return Err(ToolError::rejected_update("no update fields provided"));
    }
    let detail = context.client.update_trip(input.trip_id, &body).await?;
    Ok(project_trip_detail(detail))
}

async fn set_trip_places_handler(
    context: Arc<ToolContext>,
    input: SetTripPlacesInput,
) -> Result<TripDetailView, ToolError> {
    let detail = context
        .client
        .set_trip_places(input.trip_id, &input.place_ids)
        .await?;
    Ok(project_trip_detail(detail))
}

async fn delete_trip_handler(
    context: Arc<ToolContext>,
    input: DeleteTripInput,
) -> Result<DeletedView, ToolError> {
    context.client.delete_trip(input.trip_id).await?;
    Ok(DeletedView::new(input.trip_id))
}

pub fn register_write_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::write(
            "create_trip",
            "Create a TRIP trip. Returns the compact trip overview after applying optional notes/archival/linked-place fields.",
        ),
        create_trip_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "update_trip",
            "Update a trip with explicit patch semantics (omitted unchanged, null clears where supported). Returns the compact trip overview.",
        )
        .with_idempotent(true),
        update_trip_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "set_trip_places",
            "Replace the set of places linked to a trip (empty list clears links). Returns the compact trip overview.",
        )
        .with_idempotent(true),
        set_trip_places_handler,
    );
    register_tool(
        router,
        ToolSpec::destructive_write(
            "delete_trip",
            "Delete a trip and its days/items/bookings/lists. Destructive; relies on host approval.",
        ),
        delete_trip_handler,
    )
}

#[cfg(test)]
mod tests;
