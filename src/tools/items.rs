use std::collections::HashSet;
use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tools::days::{item_detail_from_wire, ItemDetailView};
use crate::tools::registry::{register_tool, ToolContext, ToolError, ToolSpec, TripMcpServer};
use crate::tools::views::{DeletedView, IdName, LinkValue, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};
use crate::trip::api::trips::{ItemCreateBody, ItemUpdateBody, TripDetailWire, TripItemWire};
use crate::trip::patch::Patch;
use crate::trip::query::{
    id_in_range, matches_any_ci, resolve_limit, sort_by_key_stable, validate_id_range, Page,
    QueryError,
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListTripItemsInput {
    pub trip_id: i64,

    #[serde(default)]
    #[schemars(description = "Day IDs to include")]
    pub day_ids: Option<Vec<i64>>,

    #[serde(default)]
    #[schemars(description = "Case-insensitive substring match on item text or comment")]
    pub text_contains: Option<String>,

    #[serde(default)]
    #[schemars(description = "Statuses to include (pending, booked, constraint, optional)")]
    pub statuses: Option<Vec<String>>,

    #[serde(default)]
    #[schemars(description = "Only items linked to this place ID")]
    pub place_id: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Only items paid by this username")]
    pub paid_by: Option<String>,

    #[serde(default)]
    #[schemars(description = "Exact item IDs to include")]
    pub ids: Option<Vec<i64>>,

    #[serde(default)]
    #[schemars(description = "Inclusive minimum item ID")]
    pub id_min: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Inclusive maximum item ID")]
    pub id_max: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Paging offset (default 0)")]
    pub offset: Option<usize>,

    #[serde(default)]
    #[schemars(description = "Page size (default 20, maximum 100)")]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TripItemSummary {
    pub id: i64,
    pub day_id: i64,
    pub day_label: String,
    pub time: Option<String>,
    pub text: String,
    pub comment: Option<String>,
    pub price: Option<f64>,
    pub status: Option<String>,
    pub paid_by: Option<String>,
    pub place: Option<IdName>,
    pub links: Option<Vec<Value>>,
}

fn project_items(
    trip: TripDetailWire,
    input: &ListTripItemsInput,
) -> Result<Page<TripItemSummary>, QueryError> {
    validate_id_range(input.id_min, input.id_max)?;
    let offset = input.offset.unwrap_or(0);
    let limit = resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)?;
    let day_set: Option<HashSet<i64>> = input
        .day_ids
        .as_ref()
        .map(|ids| ids.iter().copied().collect());
    let id_set: Option<HashSet<i64>> = input.ids.as_ref().map(|ids| ids.iter().copied().collect());

    let mut items: Vec<TripItemSummary> = Vec::new();
    for day in trip.days {
        let day_id = day.id;
        let day_label = day.label;
        for TripItemWire {
            id,
            time,
            text,
            comment,
            price,
            status,
            links,
            place,
            paid_by,
            ..
        } in day.items
        {
            if let Some(days) = day_set.as_ref() {
                if !days.contains(&day_id) {
                    continue;
                }
            }
            if let Some(needle) = input.text_contains.as_deref() {
                let fields = [text.as_str(), comment.as_deref().unwrap_or("")];
                if !matches_any_ci(fields, needle) {
                    continue;
                }
            }
            if let Some(statuses) = input.statuses.as_ref() {
                let matches_status = status.as_deref().is_some_and(|current| {
                    statuses
                        .iter()
                        .any(|wanted| wanted.eq_ignore_ascii_case(current))
                });
                if !matches_status {
                    continue;
                }
            }
            if let Some(place_id) = input.place_id {
                if place.as_ref().map(|p| p.id) != Some(place_id) {
                    continue;
                }
            }
            if let Some(paid_by_filter) = input.paid_by.as_deref() {
                if paid_by.as_deref() != Some(paid_by_filter) {
                    continue;
                }
            }
            if let Some(ids) = id_set.as_ref() {
                if !ids.contains(&id) {
                    continue;
                }
            }
            if !id_in_range(id, input.id_min, input.id_max) {
                continue;
            }
            items.push(TripItemSummary {
                id,
                day_id,
                day_label: day_label.clone(),
                time,
                text,
                comment,
                price,
                status,
                paid_by,
                place: place.map(|p| IdName::new(p.id, p.name)),
                links,
            });
        }
    }
    sort_by_key_stable(&mut items, |item| (item.day_id, item.id));
    Ok(Page::from_filtered(items, offset, limit))
}

async fn list_trip_items_handler(
    context: Arc<ToolContext>,
    input: ListTripItemsInput,
) -> Result<Page<TripItemSummary>, ToolError> {
    validate_id_range(input.id_min, input.id_max)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    let trip = context.client.fetch_trip(input.trip_id).await?;
    project_items(trip, &input).map_err(|err| ToolError::validation(err.to_string()))
}

pub fn register_read_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    register_tool(
        router,
        ToolSpec::read(
            "list_trip_items",
            "List itinerary item summaries for one trip across days with day reference. Place is a compact {id,name} reference, never a nested place payload. Supports day, text, status, place, paid_by, ID/range filters and bounded paging.",
        ),
        list_trip_items_handler,
    )
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateItemInput {
    pub trip_id: i64,
    pub day_id: i64,
    #[schemars(description = "Itinerary item text")]
    pub text: String,
    #[serde(default)]
    #[schemars(description = "Optional time (HH or HH:MM)")]
    pub time: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lng: Option<f64>,
    #[serde(default)]
    pub price: Option<f64>,
    #[serde(default)]
    #[schemars(description = "pending, booked, constraint, or optional")]
    pub status: Option<String>,
    #[serde(default)]
    #[schemars(description = "Links as URL strings or {url,title} objects")]
    pub links: Option<Vec<LinkValue>>,
    #[serde(default)]
    #[schemars(description = "Linked trip place ID")]
    pub place: Option<i64>,
    #[serde(default)]
    #[schemars(description = "Trip member username who paid")]
    pub paid_by: Option<String>,
    #[serde(default)]
    #[schemars(description = "Existing trip attachment IDs to link")]
    pub attachment_ids: Option<Vec<i64>>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateItemInput {
    pub trip_id: i64,
    pub day_id: i64,
    pub item_id: i64,
    #[serde(default)]
    pub time: Patch<String>,
    #[serde(default)]
    #[schemars(description = "New text; null/empty rejected")]
    pub text: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Comment; null clears")]
    pub comment: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Latitude; null clears")]
    pub lat: Patch<f64>,
    #[serde(default)]
    #[schemars(description = "Longitude; null clears")]
    pub lng: Patch<f64>,
    #[serde(default)]
    #[schemars(description = "Price; null clears")]
    pub price: Patch<f64>,
    #[serde(default)]
    #[schemars(
        description = "Status patch; null clears, values pending/booked/constraint/optional"
    )]
    pub status: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Links patch (URL strings or {url,title}); null clears")]
    pub links: Patch<Vec<LinkValue>>,
    #[serde(default)]
    #[schemars(description = "Place reference patch; null clears link to place")]
    pub place: Patch<i64>,
    #[serde(default)]
    #[schemars(description = "Move item to this day ID within the same trip")]
    pub target_day_id: Option<i64>,
    #[serde(default)]
    #[schemars(description = "Paid-by patch; null clears")]
    pub paid_by: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Attachment IDs patch; empty list clears attachments")]
    pub attachment_ids: Option<Vec<i64>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteItemInput {
    pub trip_id: i64,
    pub day_id: i64,
    pub item_id: i64,
}

fn normalize_status(value: &str) -> Result<String, ToolError> {
    let lower = value.trim().to_ascii_lowercase();
    match lower.as_str() {
        "pending" | "booked" | "constraint" | "optional" => Ok(lower),
        _ => Err(ToolError::validation(
            "status must be one of pending, booked, constraint, optional",
        )),
    }
}

async fn create_item_handler(
    context: Arc<ToolContext>,
    input: CreateItemInput,
) -> Result<ItemDetailView, ToolError> {
    let status = match input.status {
        Some(status) => Some(normalize_status(&status)?),
        None => None,
    };
    if let Some(paid_by) = input.paid_by.as_deref() {
        if paid_by.trim().is_empty() {
            return Err(ToolError::validation("paid_by must not be empty"));
        }
    }
    let body = ItemCreateBody {
        time: input.time,
        text: input.text,
        comment: input.comment,
        lat: input.lat,
        lng: input.lng,
        price: input.price,
        status,
        links: input.links,
        place: input.place,
        paid_by: input.paid_by,
        attachment_ids: input.attachment_ids.unwrap_or_default(),
    };
    let item = context
        .client
        .create_item(input.trip_id, input.day_id, &body)
        .await?;
    let day_id = item.day_id.unwrap_or(input.day_id);
    Ok(item_detail_from_wire(day_id, item, false))
}

async fn update_item_handler(
    context: Arc<ToolContext>,
    input: UpdateItemInput,
) -> Result<ItemDetailView, ToolError> {
    if matches!(input.text, Patch::Null) {
        return Err(ToolError::rejected_update("text cannot be cleared"));
    }
    if let Patch::Value(text) = &input.text {
        if text.trim().is_empty() {
            return Err(ToolError::rejected_update("text cannot be empty"));
        }
    }
    let status = match input.status {
        Patch::Absent => Patch::Absent,
        Patch::Null => Patch::Null,
        Patch::Value(status) => Patch::Value(normalize_status(&status)?),
    };
    let paid_by = match input.paid_by {
        Patch::Value(ref value) if value.trim().is_empty() => {
            return Err(ToolError::rejected_update(
                "paid_by must not be empty; use null to clear",
            ))
        }
        other => other,
    };
    let body = ItemUpdateBody {
        time: input.time,
        text: input.text,
        comment: input.comment,
        lat: input.lat,
        lng: input.lng,
        price: input.price,
        status,
        links: input.links,
        place: input.place,
        day_id: input.target_day_id,
        paid_by,
        attachment_ids: input.attachment_ids,
    };
    if body.is_empty() {
        return Err(ToolError::rejected_update("no update fields provided"));
    }
    let item = context
        .client
        .update_item(input.trip_id, input.day_id, input.item_id, &body)
        .await?;
    let day_id = item.day_id.unwrap_or(input.day_id);
    Ok(item_detail_from_wire(day_id, item, false))
}

async fn delete_item_handler(
    context: Arc<ToolContext>,
    input: DeleteItemInput,
) -> Result<DeletedView, ToolError> {
    context
        .client
        .delete_item(input.trip_id, input.day_id, input.item_id)
        .await?;
    Ok(DeletedView::new(input.item_id))
}

pub fn register_write_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::write(
            "create_item",
            "Create an itinerary item on a day with optional links (URL strings or {url,title} objects), place, paid_by, and attachment IDs. Returns the compact item detail with place reference.",
        ),
        create_item_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "update_item",
            "Update an itinerary item with patch semantics, including day moves (target_day_id), clearing place/paid_by/comment/links/attachments with null or [], and titled links. Returns the compact item detail.",
        )
        .with_idempotent(true),
        update_item_handler,
    );
    register_tool(
        router,
        ToolSpec::destructive_write(
            "delete_item",
            "Delete an itinerary item from a day. Destructive; relies on host approval.",
        ),
        delete_item_handler,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trip::api::trips::{PlaceRefWire, TripDayWire};

    fn sample_trip() -> TripDetailWire {
        let mut trip: TripDetailWire =
            serde_json::from_str(include_str!("../../test/fixtures/trip_detail.json")).unwrap();
        trip.days.push(TripDayWire {
            id: 202,
            label: "Day 2".into(),
            dt: Some("2026-04-02".into()),
            notes: None,
            items: vec![
                TripItemWire {
                    id: 303,
                    time: Some("10:00".into()),
                    text: "Synthetic temple walk".into(),
                    comment: Some("Bring water".into()),
                    lat: None,
                    lng: None,
                    price: Some(5.0),
                    status: Some("pending".into()),
                    gpx: None,
                    links: None,
                    place: Some(PlaceRefWire {
                        id: 402,
                        name: "Synthetic Park".into(),
                    }),
                    image: None,
                    image_id: None,
                    images: vec![],
                    day_id: Some(202),
                    paid_by: Some("friend".into()),
                    attachments: vec![],
                },
                TripItemWire {
                    id: 302,
                    time: None,
                    text: "Synthetic lunch idea".into(),
                    comment: None,
                    lat: None,
                    lng: None,
                    price: None,
                    status: Some("optional".into()),
                    gpx: None,
                    links: None,
                    place: None,
                    image: None,
                    image_id: None,
                    images: vec![],
                    day_id: Some(202),
                    paid_by: None,
                    attachments: vec![],
                },
            ],
            bookings: vec![],
        });
        trip
    }

    fn input() -> ListTripItemsInput {
        ListTripItemsInput {
            trip_id: 101,
            day_ids: None,
            text_contains: None,
            statuses: None,
            place_id: None,
            paid_by: None,
            ids: None,
            id_min: None,
            id_max: None,
            offset: None,
            limit: None,
        }
    }

    #[test]
    fn cross_day_summaries_sort_and_keep_place_reference_only() {
        let page = project_items(sample_trip(), &input()).unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(
            page.items
                .iter()
                .map(|i| (i.day_id, i.id))
                .collect::<Vec<_>>(),
            vec![(201, 301), (202, 302), (202, 303)]
        );
        assert_eq!(
            page.items[2].place,
            Some(IdName::new(402, "Synthetic Park"))
        );
        let text = serde_json::to_string(&page).unwrap();
        assert!(!text.contains("Synthetic place description"));
        assert!(!text.contains("\"place\":{\"id\":402,\"name\":\"Synthetic Park\",\"lat\""));
    }

    #[test]
    fn all_filters_combine_correctly() {
        let mut filter = input();
        filter.day_ids = Some(vec![202]);
        let page = project_items(sample_trip(), &filter).unwrap();
        assert_eq!(
            page.items.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![302, 303]
        );

        let mut filter = input();
        filter.text_contains = Some("TEMPLE".into());
        let page = project_items(sample_trip(), &filter).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 303);

        let mut filter = input();
        filter.statuses = Some(vec!["optional".into(), "booked".into()]);
        let page = project_items(sample_trip(), &filter).unwrap();
        assert_eq!(
            page.items.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![301, 302]
        );

        let mut filter = input();
        filter.place_id = Some(402);
        let page = project_items(sample_trip(), &filter).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 303);

        let mut filter = input();
        filter.paid_by = Some("owner".into());
        let page = project_items(sample_trip(), &filter).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 301);

        let mut filter = input();
        filter.ids = Some(vec![303, 302]);
        filter.id_min = Some(302);
        filter.id_max = Some(303);
        let page = project_items(sample_trip(), &filter).unwrap();
        assert_eq!(
            page.items.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![302, 303]
        );
    }

    #[test]
    fn paging_and_invalid_ranges() {
        let mut filter = input();
        filter.offset = Some(2);
        filter.limit = Some(2);
        let page = project_items(sample_trip(), &filter).unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 303);
        assert!(!page.has_more);

        let mut filter = input();
        filter.id_min = Some(9);
        filter.id_max = Some(3);
        assert!(matches!(
            project_items(sample_trip(), &filter),
            Err(QueryError::InvalidIdRange { .. })
        ));

        let mut filter = input();
        filter.limit = Some(0);
        assert!(matches!(
            project_items(sample_trip(), &filter),
            Err(QueryError::ZeroLimit)
        ));
    }
}
