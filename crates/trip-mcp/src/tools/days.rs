use std::collections::HashSet;
use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tools::registry::{register_tool, ToolContext, ToolError, ToolSpec, TripMcpServer};
use crate::tools::views::{
    AttachmentMeta, DeletedView, IdName, DEFAULT_TRIP_DAYS_LIMIT, MAX_TRIP_DAYS_LIMIT,
};
use crate::trip::api::bookings::TripBookingWire;
use crate::trip::api::trips::{
    DayCreateBody, DayUpdateBody, ImageRefWire, TripDayWire, TripItemWire,
};
use crate::trip::patch::Patch;
use crate::trip::query::{
    contains_ci, id_in_range, resolve_limit, sort_by_key_stable, validate_id_range, Page,
    QueryError,
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetTripDaysInput {
    pub trip_id: i64,

    #[serde(default)]
    #[schemars(description = "Exact day IDs to return")]
    pub day_ids: Option<Vec<i64>>,

    #[serde(default)]
    #[schemars(description = "Case-insensitive substring match on day label")]
    pub name_contains: Option<String>,

    #[serde(default)]
    #[schemars(description = "Inclusive start date (YYYY-MM-DD)")]
    pub date_from: Option<String>,

    #[serde(default)]
    #[schemars(description = "Inclusive end date (YYYY-MM-DD)")]
    pub date_to: Option<String>,

    #[serde(default)]
    #[schemars(description = "Inclusive minimum day ID")]
    pub day_id_min: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Inclusive maximum day ID")]
    pub day_id_max: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Include item media fields (image, images, gpx); default false")]
    pub include_media: bool,

    #[serde(default)]
    #[schemars(description = "Paging offset (default 0)")]
    pub offset: Option<usize>,

    #[serde(default)]
    #[schemars(description = "Page size (default 3, maximum 10)")]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImageRefView {
    pub id: i64,
    pub url: String,
}

impl From<ImageRefWire> for ImageRefView {
    fn from(image: ImageRefWire) -> Self {
        Self {
            id: image.id,
            url: image.url,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemDetailView {
    pub id: i64,
    pub day_id: i64,
    pub time: Option<String>,
    pub text: String,
    pub comment: Option<String>,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub price: Option<f64>,
    pub status: Option<String>,
    pub links: Option<Vec<Value>>,
    pub place: Option<IdName>,
    pub paid_by: Option<String>,
    pub attachments: Vec<AttachmentMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<ImageRefView>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpx: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BookingDetailView {
    pub id: i64,
    pub day_id: i64,
    #[serde(rename = "type")]
    pub booking_type: String,
    pub label: String,
    pub reference: Option<String>,
    pub notes: Option<String>,
    pub attachments: Vec<AttachmentMeta>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DayDetailView {
    pub id: i64,
    pub label: String,
    pub date: Option<String>,
    pub notes: Option<String>,
    pub items: Vec<ItemDetailView>,
    pub bookings: Vec<BookingDetailView>,
}

pub(crate) fn item_detail_from_wire(
    day_id: i64,
    item: TripItemWire,
    include_media: bool,
) -> ItemDetailView {
    ItemDetailView {
        id: item.id,
        day_id,
        time: item.time,
        text: item.text,
        comment: item.comment,
        lat: item.lat,
        lng: item.lng,
        price: item.price,
        status: item.status,
        links: item.links,
        place: item.place.map(|place| IdName::new(place.id, place.name)),
        paid_by: item.paid_by,
        attachments: item.attachments.into_iter().map(Into::into).collect(),
        image: if include_media { item.image } else { None },
        images: if include_media {
            Some(item.images.into_iter().map(Into::into).collect())
        } else {
            None
        },
        gpx: if include_media { Some(item.gpx) } else { None },
    }
}

pub(crate) fn booking_detail_from_wire(day_id: i64, booking: TripBookingWire) -> BookingDetailView {
    BookingDetailView {
        id: booking.id,
        day_id: booking.day_id.unwrap_or(day_id),
        booking_type: booking
            .booking_type
            .unwrap_or_else(|| "generic".to_string()),
        label: booking.label,
        reference: booking.reference,
        notes: booking.notes,
        attachments: booking.attachments.into_iter().map(Into::into).collect(),
    }
}

pub(crate) fn day_detail_from_wire(day: TripDayWire, include_media: bool) -> DayDetailView {
    let day_id = day.id;
    DayDetailView {
        id: day.id,
        label: day.label,
        date: day.dt,
        notes: day.notes,
        items: day
            .items
            .into_iter()
            .map(|item| item_detail_from_wire(day_id, item, include_media))
            .collect(),
        bookings: day
            .bookings
            .into_iter()
            .map(|booking| booking_detail_from_wire(day_id, booking))
            .collect(),
    }
}

fn is_valid_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return false;
    }
    let month = (bytes[5] - b'0') * 10 + (bytes[6] - b'0');
    let day = (bytes[8] - b'0') * 10 + (bytes[9] - b'0');
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn project_days(
    days: Vec<TripDayWire>,
    input: &GetTripDaysInput,
) -> Result<Page<DayDetailView>, QueryError> {
    let has_day_ids = match input.day_ids.as_ref() {
        Some(ids) if ids.is_empty() => {
            return Err(QueryError::InvalidSelector(
                "day_ids must not be empty when provided".to_string(),
            ))
        }
        Some(_) => true,
        None => false,
    };
    if let Some(name) = input.name_contains.as_deref() {
        if name.is_empty() {
            return Err(QueryError::InvalidSelector(
                "name_contains must not be empty when provided".to_string(),
            ));
        }
    }
    let has_name = input.name_contains.is_some();
    let has_date = input.date_from.is_some() || input.date_to.is_some();
    let has_id_range = input.day_id_min.is_some() || input.day_id_max.is_some();
    if !(has_day_ids || has_name || has_date || has_id_range) {
        return Err(QueryError::InvalidSelector(
            "requires at least one selector: day_ids, name_contains, date_from/date_to, or day_id_min/day_id_max"
                .to_string(),
        ));
    }
    validate_id_range(input.day_id_min, input.day_id_max)?;
    for (label, value) in [
        ("date_from", input.date_from.as_deref()),
        ("date_to", input.date_to.as_deref()),
    ] {
        if let Some(value) = value {
            if !is_valid_iso_date(value) {
                return Err(QueryError::InvalidSelector(format!(
                    "{label} must be a valid YYYY-MM-DD date"
                )));
            }
        }
    }
    if let (Some(from), Some(to)) = (input.date_from.as_deref(), input.date_to.as_deref()) {
        if from > to {
            return Err(QueryError::InvalidSelector(
                "date_from must be less than or equal to date_to".to_string(),
            ));
        }
    }
    let offset = input.offset.unwrap_or(0);
    let limit = resolve_limit(input.limit, DEFAULT_TRIP_DAYS_LIMIT, MAX_TRIP_DAYS_LIMIT)?;
    let day_id_set: Option<HashSet<i64>> = input
        .day_ids
        .as_ref()
        .map(|ids| ids.iter().copied().collect());

    let mut views: Vec<DayDetailView> = days
        .into_iter()
        .filter(|day| {
            if let Some(ids) = day_id_set.as_ref() {
                if !ids.contains(&day.id) {
                    return false;
                }
            }
            if let Some(name) = input.name_contains.as_deref() {
                if !contains_ci(&day.label, name) {
                    return false;
                }
            }
            if let Some(from) = input.date_from.as_deref() {
                if day.dt.as_deref().is_none_or(|date| date < from) {
                    return false;
                }
            }
            if let Some(to) = input.date_to.as_deref() {
                if day.dt.as_deref().is_none_or(|date| date > to) {
                    return false;
                }
            }
            id_in_range(day.id, input.day_id_min, input.day_id_max)
        })
        .map(|day| day_detail_from_wire(day, input.include_media))
        .collect();

    sort_by_key_stable(&mut views, |day| {
        (
            day.date.is_none(),
            day.date.clone().unwrap_or_default(),
            day.id,
        )
    });
    Ok(Page::from_filtered(views, offset, limit))
}

async fn get_trip_days_handler(
    context: Arc<ToolContext>,
    input: GetTripDaysInput,
) -> Result<Page<DayDetailView>, ToolError> {
    // Validate selectors/limits before making a backend call.
    project_days(Vec::new(), &input).map_err(|err| ToolError::validation(err.to_string()))?;
    let trip = context.client.fetch_trip(input.trip_id).await?;
    project_days(trip.days, &input).map_err(|err| ToolError::validation(err.to_string()))
}

pub fn register_read_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    register_tool(
        router,
        ToolSpec::read(
            "get_trip_days",
            "Get full detail for matching days of a trip: day notes plus its itinerary items and bookings. Requires at least one selector (day_ids, name_contains, date_from/date_to, or day_id_min/day_id_max). Item places are compact {id,name} references; item media (image/images/gpx) is omitted unless include_media=true.",
        ),
        get_trip_days_handler,
    )
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateDayInput {
    pub trip_id: i64,
    #[schemars(description = "Day label")]
    pub label: String,
    #[serde(default)]
    #[schemars(description = "Optional date (YYYY-MM-DD)")]
    pub date: Option<String>,
    #[serde(default)]
    #[schemars(description = "Optional day notes")]
    pub notes: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateDayInput {
    pub trip_id: i64,
    pub day_id: i64,
    #[serde(default)]
    #[schemars(description = "New label; omitted preserves the existing label; null is rejected")]
    pub label: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Date (YYYY-MM-DD); null clears")]
    pub date: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Day notes; null clears")]
    pub notes: Patch<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteDayInput {
    pub trip_id: i64,
    pub day_id: i64,
}

async fn create_day_handler(
    context: Arc<ToolContext>,
    input: CreateDayInput,
) -> Result<DayDetailView, ToolError> {
    if let Some(date) = input.date.as_deref() {
        if !is_valid_iso_date(date) {
            return Err(ToolError::validation(
                "date must be a valid YYYY-MM-DD date",
            ));
        }
    }
    let day = context
        .client
        .create_day(
            input.trip_id,
            &DayCreateBody {
                label: input.label,
                date: input.date,
            },
        )
        .await?;
    let day = if let Some(notes) = input.notes {
        let body = DayUpdateBody {
            label: day.label,
            date: Patch::Absent,
            notes: Patch::value(notes),
        };
        context
            .client
            .update_day(input.trip_id, day.id, &body)
            .await?
    } else {
        day
    };
    Ok(day_detail_from_wire(day, false))
}

async fn update_day_handler(
    context: Arc<ToolContext>,
    input: UpdateDayInput,
) -> Result<DayDetailView, ToolError> {
    if matches!(input.label, Patch::Null) {
        return Err(ToolError::rejected_update("label cannot be cleared"));
    }
    if let Patch::Value(date) = &input.date {
        if !is_valid_iso_date(date) {
            return Err(ToolError::validation(
                "date must be a valid YYYY-MM-DD date",
            ));
        }
    }
    if input.label.is_absent() && input.date.is_absent() && input.notes.is_absent() {
        return Err(ToolError::rejected_update("no update fields provided"));
    }
    let label = match input.label {
        Patch::Value(label) => label,
        Patch::Absent => {
            let trip = context.client.fetch_trip(input.trip_id).await?;
            trip.days
                .into_iter()
                .find(|day| day.id == input.day_id)
                .map(|day| day.label)
                .ok_or_else(|| {
                    ToolError::not_found(format!(
                        "day {} not found for trip {}",
                        input.day_id, input.trip_id
                    ))
                })?
        }
        Patch::Null => unreachable!("null label rejected above"),
    };
    let body = DayUpdateBody {
        label,
        date: input.date,
        notes: input.notes,
    };
    let day = context
        .client
        .update_day(input.trip_id, input.day_id, &body)
        .await?;
    Ok(day_detail_from_wire(day, false))
}

async fn delete_day_handler(
    context: Arc<ToolContext>,
    input: DeleteDayInput,
) -> Result<DeletedView, ToolError> {
    context
        .client
        .delete_day(input.trip_id, input.day_id)
        .await?;
    Ok(DeletedView::new(input.day_id))
}

pub fn register_write_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::write(
            "create_day",
            "Create a day on a trip, optionally with date and notes. Returns the compact day detail.",
        ),
        create_day_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "update_day",
            "Update a day with patch semantics; omitted label/date/notes are preserved, null clears date/notes. Returns the compact day detail.",
        )
        .with_idempotent(true),
        update_day_handler,
    );
    register_tool(
        router,
        ToolSpec::destructive_write(
            "delete_day",
            "Delete a day and its items/bookings. Destructive; relies on host approval.",
        ),
        delete_day_handler,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trip::api::trips::TripDetailWire;

    fn fixture_trip() -> TripDetailWire {
        serde_json::from_str(include_str!("../../test/fixtures/trip_detail.json")).unwrap()
    }

    fn base_input() -> GetTripDaysInput {
        GetTripDaysInput {
            trip_id: 101,
            day_ids: None,
            name_contains: None,
            date_from: None,
            date_to: None,
            day_id_min: None,
            day_id_max: None,
            include_media: false,
            offset: None,
            limit: None,
        }
    }

    fn sample_days() -> Vec<TripDayWire> {
        let mut days = fixture_trip().days;
        days.push(TripDayWire {
            id: 203,
            label: "Osaka Food Day".into(),
            dt: Some("2026-04-03".into()),
            notes: Some("Synthetic food notes".into()),
            items: vec![],
            bookings: vec![],
        });
        days.push(TripDayWire {
            id: 202,
            label: "Osaka Castle Day".into(),
            dt: Some("2026-04-02".into()),
            notes: None,
            items: vec![],
            bookings: vec![],
        });
        days
    }

    #[test]
    fn requires_selector_and_validates_ranges() {
        let days = sample_days();
        let err = project_days(days.clone(), &base_input()).unwrap_err();
        assert!(matches!(err, QueryError::InvalidSelector(_)));
        assert!(err.to_string().contains("at least one selector"));

        let mut bad_ids = base_input();
        bad_ids.day_ids = Some(vec![]);
        assert!(project_days(days.clone(), &bad_ids).is_err());

        let mut bad_range = base_input();
        bad_range.day_id_min = Some(10);
        bad_range.day_id_max = Some(5);
        assert!(matches!(
            project_days(days.clone(), &bad_range),
            Err(QueryError::InvalidIdRange { .. })
        ));

        let mut bad_dates = base_input();
        bad_dates.date_from = Some("2026-04-05".into());
        bad_dates.date_to = Some("2026-04-01".into());
        assert!(matches!(
            project_days(days.clone(), &bad_dates),
            Err(QueryError::InvalidSelector(_))
        ));

        let mut invalid_date = base_input();
        invalid_date.date_from = Some("04/01/2026".into());
        assert!(matches!(
            project_days(days.clone(), &invalid_date),
            Err(QueryError::InvalidSelector(_))
        ));

        let mut over_limit = base_input();
        over_limit.name_contains = Some("Osaka".into());
        over_limit.limit = Some(11);
        assert!(matches!(
            project_days(days, &over_limit),
            Err(QueryError::LimitExceeded { .. })
        ));
    }

    #[test]
    fn selectors_by_name_ids_dates_and_range_return_same_matching_days() {
        let days = sample_days();
        let mut by_name = base_input();
        by_name.name_contains = Some("osaka".into());
        let page = project_days(days.clone(), &by_name).unwrap();
        assert_eq!(
            page.items.iter().map(|d| d.id).collect::<Vec<_>>(),
            vec![202, 203]
        );
        assert_eq!(page.total, 2);

        let mut by_ids = base_input();
        by_ids.day_ids = Some(vec![203, 202]);
        let page_ids = project_days(days.clone(), &by_ids).unwrap();
        assert_eq!(
            page_ids.items.iter().map(|d| d.id).collect::<Vec<_>>(),
            vec![202, 203]
        );

        let mut by_dates = base_input();
        by_dates.date_from = Some("2026-04-02".into());
        by_dates.date_to = Some("2026-04-03".into());
        let page_dates = project_days(days.clone(), &by_dates).unwrap();
        assert_eq!(
            page_dates.items.iter().map(|d| d.id).collect::<Vec<_>>(),
            vec![202, 203]
        );

        let mut by_id_range = base_input();
        by_id_range.day_id_min = Some(202);
        by_id_range.day_id_max = Some(203);
        let page_range = project_days(days, &by_id_range).unwrap();
        assert_eq!(
            page_range.items.iter().map(|d| d.id).collect::<Vec<_>>(),
            vec![202, 203]
        );

        let mut unmatched = base_input();
        unmatched.name_contains = Some("Kyoto".into());
        let page = project_days(sample_days(), &unmatched).unwrap();
        assert_eq!(page.total, 0);
        assert!(page.items.is_empty());
    }

    #[test]
    fn days_default_limit_3_max_10_and_paging() {
        let days = sample_days();
        let mut input = base_input();
        input.name_contains = Some("Day".into());
        let page = project_days(days.clone(), &input).unwrap();
        assert_eq!(page.limit, 3);
        assert_eq!(page.total, 3);

        input.limit = Some(10);
        input.offset = Some(1);
        input.limit = Some(1);
        let page = project_days(days, &input).unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 202);
        assert!(page.has_more);
    }

    #[test]
    fn day_detail_keeps_place_reference_and_omits_media_unless_requested() {
        let mut days = sample_days();
        days[0].items[0].image = Some("/api/assets/synthetic.png".into());
        days[0].items[0].images = vec![ImageRefWire {
            id: 1,
            url: "/api/assets/synthetic.png".into(),
        }];
        days[0].items[0].gpx = Some("<gpx/>".into());

        let mut input = base_input();
        input.day_ids = Some(vec![201]);
        let page = project_days(days.clone(), &input).unwrap();
        let value = serde_json::to_value(&page).unwrap();
        let item = &value["items"][0]["items"][0];
        assert_eq!(
            item["place"],
            serde_json::json!({"id": 401, "name": "Synthetic Museum"})
        );
        assert!(item.get("image").is_none());
        assert!(item.get("images").is_none());
        assert!(item.get("gpx").is_none());
        assert!(!value.to_string().contains("Synthetic place description"));
        assert_eq!(value["items"][0]["bookings"][0]["day_id"], 201);
        assert_eq!(
            value["items"][0]["bookings"][0]["attachments"][0]["filename"],
            "example-confirmation.pdf"
        );
        assert!(value["items"][0]["bookings"][0]["attachments"][0]
            .get("stored_filename")
            .is_none());

        input.include_media = true;
        let page = project_days(days, &input).unwrap();
        let value = serde_json::to_value(&page).unwrap();
        let item = &value["items"][0]["items"][0];
        assert_eq!(item["image"], "/api/assets/synthetic.png");
        assert_eq!(item["images"][0]["id"], 1);
        assert_eq!(item["gpx"], "<gpx/>");
    }
}
