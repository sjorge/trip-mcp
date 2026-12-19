use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tools::days::{booking_detail_from_wire, BookingDetailView};
use crate::tools::registry::{register_tool, ToolContext, ToolError, ToolSpec, TripMcpServer};
use crate::tools::views::{AttachmentMeta, DeletedView, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};
use crate::trip::api::bookings::{BookingCreateBody, BookingUpdateBody};
use crate::trip::api::trips::TripDetailWire;
use crate::trip::patch::Patch;
use crate::trip::query::{
    id_in_range, matches_any_ci, resolve_limit, sort_by_key_stable, validate_id_range, Page,
    QueryError,
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListBookingsInput {
    pub trip_id: i64,

    #[serde(default)]
    #[schemars(
        description = "Filter to these day IDs (pass selected day_ids for a day check; omit only when you need the whole trip)"
    )]
    pub day_ids: Option<Vec<i64>>,

    #[serde(default)]
    #[schemars(
        description = "Booking types to include (flight, car, hotel, activity, train, boat, generic)"
    )]
    pub types: Option<Vec<String>>,

    #[serde(default)]
    #[schemars(description = "Case-insensitive substring match on label, reference, or notes")]
    pub text_contains: Option<String>,

    #[serde(default)]
    #[schemars(description = "Exact raw booking row IDs to include (from items[].rows[].id)")]
    pub ids: Option<Vec<i64>>,

    #[serde(default)]
    #[schemars(description = "Inclusive minimum booking ID")]
    pub id_min: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Inclusive maximum booking ID")]
    pub id_max: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Paging offset (default 0)")]
    pub offset: Option<usize>,

    #[serde(default)]
    #[schemars(description = "Page size (default 20, maximum 500; 0 returns totals only)")]
    pub limit: Option<usize>,

    #[serde(default = "default_aggregate")]
    #[schemars(
        description = "Merge booking rows whose type, label, reference, notes and attachments match into one item with multiple rows (default true; set false for raw per-day rows). Each rows[].id is a separate raw booking_id for update_booking/delete_booking."
    )]
    pub aggregate: bool,
}

fn default_aggregate() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BookingRow {
    pub id: i64,
    pub day_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BookingSummary {
    #[serde(rename = "type")]
    pub booking_type: String,
    pub label: String,
    pub reference: Option<String>,
    pub notes: Option<String>,
    pub attachments: Vec<AttachmentMeta>,
    pub rows: Vec<BookingRow>,
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct BookingGroupKey {
    booking_type: String,
    label: String,
    reference: Option<String>,
    notes: Option<String>,
    attachments: Vec<(i64, String, i64)>,
}

fn booking_group_key(booking: &BookingSummary) -> BookingGroupKey {
    let mut attachments: Vec<(i64, String, i64)> = booking
        .attachments
        .iter()
        .map(|attachment| {
            (
                attachment.id,
                attachment.filename.clone(),
                attachment.file_size,
            )
        })
        .collect();
    attachments.sort_unstable();
    BookingGroupKey {
        booking_type: booking.booking_type.clone(),
        label: booking.label.clone(),
        reference: booking.reference.clone(),
        notes: booking.notes.clone(),
        attachments,
    }
}

fn aggregate_bookings(bookings: Vec<BookingSummary>) -> Vec<BookingSummary> {
    let mut group_index: HashMap<BookingGroupKey, usize> = HashMap::new();
    let mut grouped: Vec<BookingSummary> = Vec::new();
    for booking in bookings {
        let key = booking_group_key(&booking);
        if let Some(&index) = group_index.get(&key) {
            grouped[index].rows.extend(booking.rows);
        } else {
            group_index.insert(key, grouped.len());
            grouped.push(booking);
        }
    }
    grouped
}

fn project_bookings(
    trip: TripDetailWire,
    input: &ListBookingsInput,
) -> Result<Page<BookingSummary>, QueryError> {
    validate_id_range(input.id_min, input.id_max)?;
    let offset = input.offset.unwrap_or(0);
    let limit = resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)?;
    let day_set: Option<HashSet<i64>> = input
        .day_ids
        .as_ref()
        .map(|ids| ids.iter().copied().collect());
    let id_set: Option<HashSet<i64>> = input.ids.as_ref().map(|ids| ids.iter().copied().collect());
    let type_filters = input.types.as_ref();

    let mut bookings: Vec<BookingSummary> = Vec::new();
    for day in trip.days {
        let day_id = day.id;
        for booking in day.bookings {
            let booking_day_id = booking.day_id.unwrap_or(day_id);
            let booking_type = booking
                .booking_type
                .unwrap_or_else(|| "generic".to_string());
            if let Some(days) = day_set.as_ref() {
                if !days.contains(&booking_day_id) {
                    continue;
                }
            }
            if let Some(types) = type_filters {
                if !types
                    .iter()
                    .any(|kind| kind.eq_ignore_ascii_case(&booking_type))
                {
                    continue;
                }
            }
            if let Some(text) = input.text_contains.as_deref() {
                let fields = [
                    booking.label.as_str(),
                    booking.reference.as_deref().unwrap_or(""),
                    booking.notes.as_deref().unwrap_or(""),
                ];
                if !matches_any_ci(fields, text) {
                    continue;
                }
            }
            if let Some(ids) = id_set.as_ref() {
                if !ids.contains(&booking.id) {
                    continue;
                }
            }
            if !id_in_range(booking.id, input.id_min, input.id_max) {
                continue;
            }
            bookings.push(BookingSummary {
                booking_type,
                label: booking.label,
                reference: booking.reference,
                notes: booking.notes,
                attachments: booking.attachments.into_iter().map(Into::into).collect(),
                rows: vec![BookingRow {
                    id: booking.id,
                    day_id: booking_day_id,
                }],
            });
        }
    }
    sort_by_key_stable(&mut bookings, |booking| {
        let row = booking.rows.first();
        (
            row.map_or(i64::MAX, |row| row.day_id),
            row.map_or(i64::MAX, |row| row.id),
        )
    });
    let bookings = if input.aggregate {
        aggregate_bookings(bookings)
    } else {
        bookings
    };
    Ok(Page::from_filtered(bookings, offset, limit))
}

async fn list_bookings_handler(
    context: Arc<ToolContext>,
    input: ListBookingsInput,
) -> Result<Page<BookingSummary>, ToolError> {
    validate_id_range(input.id_min, input.id_max)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    let trip = context.client.fetch_trip(input.trip_id).await?;
    project_bookings(trip, &input).map_err(|err| ToolError::validation(err.to_string()))
}

pub fn register_read_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    register_tool(
        router,
        ToolSpec::read(
            "list_bookings",
            "List bookings for one trip across its days with compact attachment metadata. Call once per trip (or once with day_ids for selected days); do not call once per day with only trip_id. Each item always contains a rows array of {id, day_id} references; each rows[].id is a separate raw booking_id used by update_booking/delete_booking, which operate on one row at a time. By default aggregate=true merges booking rows whose type, label, reference, notes and attachments match into one item with multiple rows; set aggregate=false for raw per-day booking rows. Supports day, type, text, ID/range filters and bounded paging. total is the count of returned items after any grouping and filtering before paging; omit filters to discover the trip-wide total, and use limit=0 for count-only totals with no items (use aggregate=false with limit=0 for the raw booking-row count).",
        ),
        list_bookings_handler,
    )
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateBookingInput {
    pub trip_id: i64,
    pub day_id: i64,
    #[schemars(description = "Booking label")]
    pub label: String,
    #[serde(rename = "type", default)]
    #[schemars(
        description = "flight, car, hotel, activity, train, boat, or generic (default generic)"
    )]
    pub booking_type: Option<String>,
    #[serde(default)]
    #[schemars(description = "Booking reference")]
    pub reference: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    #[schemars(description = "Existing trip attachment IDs to link")]
    pub attachment_ids: Option<Vec<i64>>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateBookingInput {
    pub trip_id: i64,
    #[schemars(
        description = "Raw booking row ID from list_bookings items[].rows[].id; updates only this row"
    )]
    pub booking_id: i64,
    #[serde(default)]
    #[schemars(description = "New label; omitted preserves existing; null rejected")]
    pub label: Patch<String>,
    #[serde(rename = "type", default)]
    #[schemars(description = "New booking type (omitted preserves existing)")]
    pub booking_type: Option<String>,
    #[serde(default)]
    #[schemars(description = "Reference; null clears")]
    pub reference: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Notes; null clears")]
    pub notes: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Move booking to this day ID within the same trip")]
    pub day_id: Option<i64>,
    #[serde(default)]
    #[schemars(description = "Attachment IDs patch; empty list clears attachments")]
    pub attachment_ids: Option<Vec<i64>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteBookingInput {
    pub trip_id: i64,
    #[schemars(
        description = "Raw booking row ID from list_bookings items[].rows[].id; deletes only this row"
    )]
    pub booking_id: i64,
}

fn normalize_booking_type(value: &str) -> Result<String, ToolError> {
    let lower = value.trim().to_ascii_lowercase();
    match lower.as_str() {
        "flight" | "car" | "hotel" | "activity" | "train" | "boat" | "generic" => Ok(lower),
        _ => Err(ToolError::validation(
            "booking type must be one of flight, car, hotel, activity, train, boat, generic",
        )),
    }
}

async fn create_booking_handler(
    context: Arc<ToolContext>,
    input: CreateBookingInput,
) -> Result<BookingDetailView, ToolError> {
    let booking_type = match input.booking_type {
        Some(value) => normalize_booking_type(&value)?,
        None => "generic".to_string(),
    };
    let body = BookingCreateBody {
        booking_type,
        label: input.label,
        reference: input.reference,
        notes: input.notes,
        attachment_ids: input.attachment_ids.unwrap_or_default(),
    };
    let booking = context
        .client
        .create_booking(input.trip_id, input.day_id, &body)
        .await?;
    Ok(booking_detail_from_wire(input.day_id, booking))
}

async fn update_booking_handler(
    context: Arc<ToolContext>,
    input: UpdateBookingInput,
) -> Result<BookingDetailView, ToolError> {
    if matches!(input.label, Patch::Null) {
        return Err(ToolError::rejected_update("label cannot be cleared"));
    }
    if let Patch::Value(label) = &input.label {
        if label.trim().is_empty() {
            return Err(ToolError::rejected_update("label cannot be empty"));
        }
    }
    if input.label.is_absent()
        && input.booking_type.is_none()
        && input.reference.is_absent()
        && input.notes.is_absent()
        && input.day_id.is_none()
        && input.attachment_ids.is_none()
    {
        return Err(ToolError::rejected_update("no update fields provided"));
    }
    let booking_type = match input.booking_type {
        Some(value) => Some(normalize_booking_type(&value)?),
        None => None,
    };
    // note: backend requires label on every update and has no booking GET route,
    // so resolve the current booking via the trip.
    let trip = context.client.fetch_trip(input.trip_id).await?;
    let mut current: Option<(String, i64)> = None;
    for day in &trip.days {
        if let Some(booking) = day.bookings.iter().find(|b| b.id == input.booking_id) {
            current = Some((booking.label.clone(), booking.day_id.unwrap_or(day.id)));
            break;
        }
    }
    let Some((current_label, current_day_id)) = current else {
        return Err(ToolError::not_found(format!(
            "booking {} not found in trip {}",
            input.booking_id, input.trip_id
        )));
    };
    let label = if let Patch::Value(label) = input.label {
        label
    } else {
        current_label
    };
    let body = BookingUpdateBody {
        booking_type,
        label,
        reference: input.reference,
        notes: input.notes,
        day_id: input.day_id,
        attachment_ids: input.attachment_ids,
    };
    let booking = context
        .client
        .update_booking(input.booking_id, &body)
        .await?;
    let day_id = booking.day_id.unwrap_or(current_day_id);
    Ok(booking_detail_from_wire(day_id, booking))
}

async fn delete_booking_handler(
    context: Arc<ToolContext>,
    input: DeleteBookingInput,
) -> Result<DeletedView, ToolError> {
    let trip = context.client.fetch_trip(input.trip_id).await?;
    let exists = trip
        .days
        .iter()
        .any(|day| day.bookings.iter().any(|b| b.id == input.booking_id));
    if !exists {
        return Err(ToolError::not_found(format!(
            "booking {} not found in trip {}",
            input.booking_id, input.trip_id
        )));
    }
    context.client.delete_booking(input.booking_id).await?;
    Ok(DeletedView::new(input.booking_id))
}

pub fn register_write_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::write(
            "create_booking",
            "Create a booking on a trip day with optional reference, notes, and attachment IDs. Returns the compact booking detail.",
        ),
        create_booking_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "update_booking",
            "Update one raw booking row by booking_id with patch semantics; omitted label/type preserved, null clears reference/notes, day_id moves that row, empty attachment_ids clears attachments. Does not update other rows in an aggregated list_bookings group; call once for each rows[].id to update all occurrences. Returns the compact booking detail.",
        )
        .with_idempotent(true),
        update_booking_handler,
    );
    register_tool(
        router,
        ToolSpec::destructive_write(
            "delete_booking",
            "Delete one raw booking row by booking_id. Does not delete other rows in an aggregated list_bookings group; call once for each rows[].id to delete all occurrences. Destructive; relies on host approval.",
        ),
        delete_booking_handler,
    )
}

#[cfg(test)]
mod tests;
