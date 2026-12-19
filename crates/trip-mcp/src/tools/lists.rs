use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tools::registry::{register_tool, ToolContext, ToolError, ToolSpec, TripMcpServer};
use crate::tools::views::{DeletedView, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};
use crate::trip::api::lists::{
    ChecklistEntryCreateBody, ChecklistEntryUpdateBody, ChecklistEntryWire, ChecklistListWire,
    PackingEntryCreateBody, PackingEntryUpdateBody, PackingEntryWire, PackingListWire,
};
use crate::trip::patch::Patch;
use crate::trip::query::{contains_ci, resolve_limit, sort_by_key_stable, Page, QueryError};

pub const DEFAULT_PACKING_LIST_NAME: &str = "Default";
pub const DEFAULT_CHECKLIST_NAME: &str = "Default";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TripIdOnlyInput {
    pub trip_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ListMetadata {
    pub id: Option<i64>,
    pub name: String,
    pub is_default: bool,
    pub entry_count: usize,
}

fn metadata_page(items: Vec<ListMetadata>) -> Page<ListMetadata> {
    let total = items.len();
    let limit = total.max(1);
    Page {
        items,
        total,
        offset: 0,
        limit,
        has_more: false,
    }
}

fn project_packing_metadata(
    default_entries: Vec<PackingEntryWire>,
    named_lists: Vec<PackingListWire>,
) -> Page<ListMetadata> {
    let mut items = vec![ListMetadata {
        id: None,
        name: DEFAULT_PACKING_LIST_NAME.to_string(),
        is_default: true,
        entry_count: default_entries.len(),
    }];
    let mut named: Vec<ListMetadata> = named_lists
        .into_iter()
        .map(|list| ListMetadata {
            id: Some(list.id),
            name: list.name.unwrap_or_default(),
            is_default: false,
            entry_count: list.items.len(),
        })
        .collect();
    sort_by_key_stable(&mut named, |list| (list.name.clone(), list.id));
    items.extend(named);
    metadata_page(items)
}

fn project_checklist_metadata(
    default_entries: Vec<ChecklistEntryWire>,
    named_lists: Vec<ChecklistListWire>,
) -> Page<ListMetadata> {
    let mut items = vec![ListMetadata {
        id: None,
        name: DEFAULT_CHECKLIST_NAME.to_string(),
        is_default: true,
        entry_count: default_entries.len(),
    }];
    let mut named: Vec<ListMetadata> = named_lists
        .into_iter()
        .map(|list| ListMetadata {
            id: Some(list.id),
            name: list.name.unwrap_or_default(),
            is_default: false,
            entry_count: list.items.len(),
        })
        .collect();
    sort_by_key_stable(&mut named, |list| (list.name.clone(), list.id));
    items.extend(named);
    metadata_page(items)
}

async fn list_packing_lists_handler(
    context: Arc<ToolContext>,
    input: TripIdOnlyInput,
) -> Result<Page<ListMetadata>, ToolError> {
    let default_entries = context.client.fetch_packing_entries(input.trip_id).await?;
    let named_lists = context.client.fetch_packing_lists(input.trip_id).await?;
    Ok(project_packing_metadata(default_entries, named_lists))
}

async fn list_checklists_handler(
    context: Arc<ToolContext>,
    input: TripIdOnlyInput,
) -> Result<Page<ListMetadata>, ToolError> {
    let default_entries = context
        .client
        .fetch_checklist_entries(input.trip_id)
        .await?;
    let named_lists = context.client.fetch_checklists(input.trip_id).await?;
    Ok(project_checklist_metadata(default_entries, named_lists))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetPackingListInput {
    pub trip_id: i64,

    #[serde(default)]
    #[schemars(description = "Named packing list ID; omit for the built-in default list")]
    pub list_id: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Case-insensitive substring match on entry text")]
    pub text_contains: Option<String>,

    #[serde(default)]
    #[schemars(description = "Only return unpacked entries (default false)")]
    pub only_unpacked: bool,

    #[serde(default)]
    #[schemars(description = "Paging offset (default 0)")]
    pub offset: Option<usize>,

    #[serde(default)]
    #[schemars(description = "Page size (default 20, maximum 100)")]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PackingEntryView {
    pub id: i64,
    pub text: Option<String>,
    pub qt: Option<i64>,
    pub category: Option<String>,
    pub packed: Option<bool>,
}

fn project_packing_entries(
    entries: Vec<PackingEntryWire>,
    input: &GetPackingListInput,
) -> Result<Page<PackingEntryView>, QueryError> {
    let offset = input.offset.unwrap_or(0);
    let limit = resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)?;
    let mut views: Vec<PackingEntryView> = entries
        .into_iter()
        .filter(|entry| {
            if let Some(needle) = input.text_contains.as_deref() {
                if !contains_ci(entry.text.as_deref().unwrap_or(""), needle) {
                    return false;
                }
            }
            !(input.only_unpacked && entry.packed == Some(true))
        })
        .map(|entry| PackingEntryView {
            id: entry.id,
            text: entry.text,
            qt: entry.qt,
            category: entry.category,
            packed: entry.packed,
        })
        .collect();
    sort_by_key_stable(&mut views, |entry| entry.id);
    Ok(Page::from_filtered(views, offset, limit))
}

async fn get_packing_list_handler(
    context: Arc<ToolContext>,
    input: GetPackingListInput,
) -> Result<Page<PackingEntryView>, ToolError> {
    resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    let entries = match input.list_id {
        None => context.client.fetch_packing_entries(input.trip_id).await?,
        Some(list_id) => {
            let lists = context.client.fetch_packing_lists(input.trip_id).await?;
            let list = lists
                .into_iter()
                .find(|list| list.id == list_id)
                .ok_or_else(|| {
                    ToolError::not_found(format!(
                        "packing list {list_id} not found for trip {}",
                        input.trip_id
                    ))
                })?;
            list.items
        }
    };
    project_packing_entries(entries, &input).map_err(|err| ToolError::validation(err.to_string()))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetChecklistInput {
    pub trip_id: i64,

    #[serde(default)]
    #[schemars(description = "Named checklist ID; omit for the built-in default checklist")]
    pub list_id: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Case-insensitive substring match on entry text")]
    pub text_contains: Option<String>,

    #[serde(default)]
    #[schemars(description = "Only return unchecked entries (default false)")]
    pub only_unchecked: bool,

    #[serde(default)]
    #[schemars(description = "Paging offset (default 0)")]
    pub offset: Option<usize>,

    #[serde(default)]
    #[schemars(description = "Page size (default 20, maximum 100)")]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChecklistEntryView {
    pub id: i64,
    pub text: Option<String>,
    pub checked: Option<bool>,
    pub notify_dt: Option<String>,
}

fn project_checklist_entries(
    entries: Vec<ChecklistEntryWire>,
    input: &GetChecklistInput,
) -> Result<Page<ChecklistEntryView>, QueryError> {
    let offset = input.offset.unwrap_or(0);
    let limit = resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)?;
    let mut views: Vec<ChecklistEntryView> = entries
        .into_iter()
        .filter(|entry| {
            if let Some(needle) = input.text_contains.as_deref() {
                if !contains_ci(entry.text.as_deref().unwrap_or(""), needle) {
                    return false;
                }
            }
            !(input.only_unchecked && entry.checked == Some(true))
        })
        .map(|entry| ChecklistEntryView {
            id: entry.id,
            text: entry.text,
            checked: entry.checked,
            notify_dt: entry.notify_dt,
        })
        .collect();
    sort_by_key_stable(&mut views, |entry| entry.id);
    Ok(Page::from_filtered(views, offset, limit))
}

async fn get_checklist_handler(
    context: Arc<ToolContext>,
    input: GetChecklistInput,
) -> Result<Page<ChecklistEntryView>, ToolError> {
    resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    let entries = match input.list_id {
        None => {
            context
                .client
                .fetch_checklist_entries(input.trip_id)
                .await?
        }
        Some(list_id) => {
            let lists = context.client.fetch_checklists(input.trip_id).await?;
            let list = lists
                .into_iter()
                .find(|list| list.id == list_id)
                .ok_or_else(|| {
                    ToolError::not_found(format!(
                        "checklist {list_id} not found for trip {}",
                        input.trip_id
                    ))
                })?;
            list.items
        }
    };
    project_checklist_entries(entries, &input).map_err(|err| ToolError::validation(err.to_string()))
}

pub fn register_read_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::read(
            "list_packing_lists",
            "List metadata for the built-in default packing list and named packing lists without entries.",
        ),
        list_packing_lists_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::read(
            "get_packing_list",
            "Read entries from one packing list: omit list_id for the built-in default list, or supply list_id for a named list. Supports text/unpacked filters and bounded paging.",
        ),
        get_packing_list_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::read(
            "list_checklists",
            "List metadata for the built-in default checklist and named checklists without entries.",
        ),
        list_checklists_handler,
    );
    register_tool(
        router,
        ToolSpec::read(
            "get_checklist",
            "Read entries from one checklist: omit list_id for the built-in default checklist, or supply list_id for a named checklist. Supports text/unchecked filters and bounded paging.",
        ),
        get_checklist_handler,
    )
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateNamedListInput {
    pub trip_id: i64,
    #[schemars(description = "Non-blank list name")]
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameNamedListInput {
    pub trip_id: i64,
    pub list_id: i64,
    #[schemars(description = "New non-blank list name")]
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteNamedListInput {
    pub trip_id: i64,
    pub list_id: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddPackingEntryInput {
    pub trip_id: i64,
    #[serde(default)]
    #[schemars(description = "Named packing list ID; omit for the built-in default list")]
    pub list_id: Option<i64>,
    #[schemars(description = "Entry text")]
    pub text: String,
    #[schemars(description = "clothes, toiletries, tech, documents, or other")]
    pub category: String,
    #[serde(default)]
    #[schemars(description = "Optional quantity")]
    pub qt: Option<i64>,
    #[serde(default)]
    #[schemars(description = "Packed flag (default false)")]
    pub packed: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdatePackingEntryInput {
    pub trip_id: i64,
    #[serde(default)]
    #[schemars(description = "Named packing list ID; omit for the built-in default list")]
    pub list_id: Option<i64>,
    pub entry_id: i64,
    #[serde(default)]
    #[schemars(description = "Text; null/blank rejected")]
    pub text: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Quantity; null clears")]
    pub qt: Patch<i64>,
    #[serde(default)]
    #[schemars(
        description = "Category; null rejected, values clothes/toiletries/tech/documents/other"
    )]
    pub category: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Packed flag; null clears")]
    pub packed: Patch<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeletePackingEntryInput {
    pub trip_id: i64,
    #[serde(default)]
    #[schemars(description = "Named packing list ID; omit for the built-in default list")]
    pub list_id: Option<i64>,
    pub entry_id: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddChecklistEntryInput {
    pub trip_id: i64,
    #[serde(default)]
    #[schemars(description = "Named checklist ID; omit for the built-in default checklist")]
    pub list_id: Option<i64>,
    #[schemars(description = "Entry text")]
    pub text: String,
    #[serde(default)]
    #[schemars(description = "Checked flag (default false)")]
    pub checked: Option<bool>,
    #[serde(default)]
    #[schemars(description = "Optional ISO datetime reminder (stored/returned as UTC)")]
    pub notify_dt: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateChecklistEntryInput {
    pub trip_id: i64,
    #[serde(default)]
    #[schemars(description = "Named checklist ID; omit for the built-in default checklist")]
    pub list_id: Option<i64>,
    pub entry_id: i64,
    #[serde(default)]
    #[schemars(description = "Text; null/blank rejected")]
    pub text: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Checked flag; null clears")]
    pub checked: Patch<bool>,
    #[serde(default)]
    #[schemars(description = "Reminder datetime; null clears")]
    pub notify_dt: Patch<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteChecklistEntryInput {
    pub trip_id: i64,
    #[serde(default)]
    #[schemars(description = "Named checklist ID; omit for the built-in default checklist")]
    pub list_id: Option<i64>,
    pub entry_id: i64,
}

fn validate_nonblank(value: &str, field: &str) -> Result<(), ToolError> {
    if value.trim().is_empty() {
        Err(ToolError::validation(format!("{field} must not be empty")))
    } else {
        Ok(())
    }
}

fn normalize_packing_category(value: &str) -> Result<String, ToolError> {
    let lower = value.trim().to_ascii_lowercase();
    match lower.as_str() {
        "clothes" | "toiletries" | "tech" | "documents" | "other" => Ok(lower),
        _ => Err(ToolError::validation(
            "category must be one of clothes, toiletries, tech, documents, other",
        )),
    }
}

fn packing_entry_view(entry: PackingEntryWire) -> PackingEntryView {
    PackingEntryView {
        id: entry.id,
        text: entry.text,
        qt: entry.qt,
        category: entry.category,
        packed: entry.packed,
    }
}

fn checklist_entry_view(entry: ChecklistEntryWire) -> ChecklistEntryView {
    ChecklistEntryView {
        id: entry.id,
        text: entry.text,
        checked: entry.checked,
        notify_dt: entry.notify_dt,
    }
}

fn packing_list_metadata(list: PackingListWire) -> ListMetadata {
    ListMetadata {
        id: Some(list.id),
        name: list.name.unwrap_or_default(),
        is_default: false,
        entry_count: list.items.len(),
    }
}

fn checklist_metadata(list: ChecklistListWire) -> ListMetadata {
    ListMetadata {
        id: Some(list.id),
        name: list.name.unwrap_or_default(),
        is_default: false,
        entry_count: list.items.len(),
    }
}

async fn create_packing_list_handler(
    context: Arc<ToolContext>,
    input: CreateNamedListInput,
) -> Result<ListMetadata, ToolError> {
    validate_nonblank(&input.name, "name")?;
    let list = context
        .client
        .create_packing_list(input.trip_id, input.name)
        .await?;
    Ok(packing_list_metadata(list))
}

async fn rename_packing_list_handler(
    context: Arc<ToolContext>,
    input: RenameNamedListInput,
) -> Result<ListMetadata, ToolError> {
    validate_nonblank(&input.name, "name")?;
    let list = context
        .client
        .rename_packing_list(input.trip_id, input.list_id, input.name)
        .await?;
    Ok(packing_list_metadata(list))
}

async fn delete_packing_list_handler(
    context: Arc<ToolContext>,
    input: DeleteNamedListInput,
) -> Result<DeletedView, ToolError> {
    context
        .client
        .delete_packing_list(input.trip_id, input.list_id)
        .await?;
    Ok(DeletedView::new(input.list_id))
}

async fn add_packing_entry_handler(
    context: Arc<ToolContext>,
    input: AddPackingEntryInput,
) -> Result<PackingEntryView, ToolError> {
    validate_nonblank(&input.text, "text")?;
    let category = normalize_packing_category(&input.category)?;
    let entry = context
        .client
        .add_packing_entry(
            input.trip_id,
            input.list_id,
            &PackingEntryCreateBody {
                text: input.text,
                qt: input.qt,
                category,
                packed: input.packed.unwrap_or(false),
            },
        )
        .await?;
    Ok(packing_entry_view(entry))
}

async fn update_packing_entry_handler(
    context: Arc<ToolContext>,
    input: UpdatePackingEntryInput,
) -> Result<PackingEntryView, ToolError> {
    if matches!(input.text, Patch::Null) {
        return Err(ToolError::rejected_update("text cannot be cleared"));
    }
    if let Patch::Value(text) = &input.text {
        if text.trim().is_empty() {
            return Err(ToolError::rejected_update("text cannot be empty"));
        }
    }
    if matches!(input.category, Patch::Null) {
        return Err(ToolError::rejected_update("category cannot be cleared"));
    }
    let category = match input.category {
        Patch::Absent => Patch::Absent,
        Patch::Null => unreachable!("null category rejected above"),
        Patch::Value(value) => Patch::Value(normalize_packing_category(&value)?),
    };
    let body = PackingEntryUpdateBody {
        text: input.text,
        qt: input.qt,
        category,
        packed: input.packed,
    };
    if body.is_empty() {
        return Err(ToolError::rejected_update("no update fields provided"));
    }
    let entry = context
        .client
        .update_packing_entry(input.trip_id, input.list_id, input.entry_id, &body)
        .await?;
    Ok(packing_entry_view(entry))
}

async fn delete_packing_entry_handler(
    context: Arc<ToolContext>,
    input: DeletePackingEntryInput,
) -> Result<DeletedView, ToolError> {
    context
        .client
        .delete_packing_entry(input.trip_id, input.list_id, input.entry_id)
        .await?;
    Ok(DeletedView::new(input.entry_id))
}

async fn create_checklist_handler(
    context: Arc<ToolContext>,
    input: CreateNamedListInput,
) -> Result<ListMetadata, ToolError> {
    validate_nonblank(&input.name, "name")?;
    let list = context
        .client
        .create_checklist(input.trip_id, input.name)
        .await?;
    Ok(checklist_metadata(list))
}

async fn rename_checklist_handler(
    context: Arc<ToolContext>,
    input: RenameNamedListInput,
) -> Result<ListMetadata, ToolError> {
    validate_nonblank(&input.name, "name")?;
    let list = context
        .client
        .rename_checklist(input.trip_id, input.list_id, input.name)
        .await?;
    Ok(checklist_metadata(list))
}

async fn delete_checklist_handler(
    context: Arc<ToolContext>,
    input: DeleteNamedListInput,
) -> Result<DeletedView, ToolError> {
    context
        .client
        .delete_checklist(input.trip_id, input.list_id)
        .await?;
    Ok(DeletedView::new(input.list_id))
}

async fn add_checklist_entry_handler(
    context: Arc<ToolContext>,
    input: AddChecklistEntryInput,
) -> Result<ChecklistEntryView, ToolError> {
    validate_nonblank(&input.text, "text")?;
    let entry = context
        .client
        .add_checklist_entry(
            input.trip_id,
            input.list_id,
            &ChecklistEntryCreateBody {
                text: input.text,
                checked: input.checked.unwrap_or(false),
                notify_dt: input.notify_dt,
            },
        )
        .await?;
    Ok(checklist_entry_view(entry))
}

async fn update_checklist_entry_handler(
    context: Arc<ToolContext>,
    input: UpdateChecklistEntryInput,
) -> Result<ChecklistEntryView, ToolError> {
    if matches!(input.text, Patch::Null) {
        return Err(ToolError::rejected_update("text cannot be cleared"));
    }
    if let Patch::Value(text) = &input.text {
        if text.trim().is_empty() {
            return Err(ToolError::rejected_update("text cannot be empty"));
        }
    }
    let body = ChecklistEntryUpdateBody {
        text: input.text,
        checked: input.checked,
        notify_dt: input.notify_dt,
    };
    if body.is_empty() {
        return Err(ToolError::rejected_update("no update fields provided"));
    }
    let entry = context
        .client
        .update_checklist_entry(input.trip_id, input.list_id, input.entry_id, &body)
        .await?;
    Ok(checklist_entry_view(entry))
}

async fn delete_checklist_entry_handler(
    context: Arc<ToolContext>,
    input: DeleteChecklistEntryInput,
) -> Result<DeletedView, ToolError> {
    context
        .client
        .delete_checklist_entry(input.trip_id, input.list_id, input.entry_id)
        .await?;
    Ok(DeletedView::new(input.entry_id))
}

pub fn register_write_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::write(
            "create_packing_list",
            "Create a named packing list on a trip. Returns compact list metadata.",
        ),
        create_packing_list_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "rename_packing_list",
            "Rename a named packing list. Returns compact list metadata.",
        )
        .with_idempotent(true),
        rename_packing_list_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::destructive_write(
            "delete_packing_list",
            "Delete a named packing list and its entries. Destructive; relies on host approval.",
        ),
        delete_packing_list_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write("add_packing_entry", "Add an entry to the built-in default packing list (omit list_id) or a named packing list (list_id). Returns the entry compact view."),
        add_packing_entry_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write("update_packing_entry", "Update a packing entry with patch semantics; omit list_id for default store or supply list_id for a named store. Returns the entry compact view.").with_idempotent(true),
        update_packing_entry_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::destructive_write("delete_packing_entry", "Delete a packing entry from default (list_id omitted) or named store. Destructive; relies on host approval."),
        delete_packing_entry_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "create_checklist",
            "Create a named checklist on a trip. Returns compact list metadata.",
        ),
        create_checklist_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "rename_checklist",
            "Rename a named checklist. Returns compact list metadata.",
        )
        .with_idempotent(true),
        rename_checklist_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::destructive_write(
            "delete_checklist",
            "Delete a named checklist and its entries. Destructive; relies on host approval.",
        ),
        delete_checklist_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write("add_checklist_entry", "Add an entry to the built-in default checklist (omit list_id) or a named checklist (list_id). Supports optional checked and notify_dt. Returns the entry compact view."),
        add_checklist_entry_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write("update_checklist_entry", "Update a checklist entry with patch semantics; omit list_id for default store or supply list_id for named store. Returns the entry compact view.").with_idempotent(true),
        update_checklist_entry_handler,
    );
    register_tool(
        router,
        ToolSpec::destructive_write("delete_checklist_entry", "Delete a checklist entry from default (list_id omitted) or named store. Destructive; relies on host approval."),
        delete_checklist_entry_handler,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn packing_fixture() -> (Vec<PackingEntryWire>, Vec<PackingListWire>) {
        let fixture: Value =
            serde_json::from_str(include_str!("../../test/fixtures/packing.json")).unwrap();
        (
            serde_json::from_value(fixture["default_entries"].clone()).unwrap(),
            serde_json::from_value(fixture["named_lists"].clone()).unwrap(),
        )
    }

    fn checklist_fixture() -> (Vec<ChecklistEntryWire>, Vec<ChecklistListWire>) {
        let fixture: Value =
            serde_json::from_str(include_str!("../../test/fixtures/checklists.json")).unwrap();
        (
            serde_json::from_value(fixture["default_entries"].clone()).unwrap(),
            serde_json::from_value(fixture["named_lists"].clone()).unwrap(),
        )
    }

    fn packing_input(list_id: Option<i64>) -> GetPackingListInput {
        GetPackingListInput {
            trip_id: 101,
            list_id,
            text_contains: None,
            only_unpacked: false,
            offset: None,
            limit: None,
        }
    }

    fn checklist_input(list_id: Option<i64>) -> GetChecklistInput {
        GetChecklistInput {
            trip_id: 101,
            list_id,
            text_contains: None,
            only_unchecked: false,
            offset: None,
            limit: None,
        }
    }

    #[test]
    fn packing_metadata_lists_default_and_named_without_entries() {
        let (default, named) = packing_fixture();
        let page = project_packing_metadata(default, named);
        assert_eq!(page.total, 3);
        assert_eq!(page.items[0].name, DEFAULT_PACKING_LIST_NAME);
        assert_eq!(page.items[0].id, None);
        assert!(page.items[0].is_default);
        assert_eq!(page.items[0].entry_count, 2);
        let named_names: Vec<&str> = page.items[1..]
            .iter()
            .map(|list| list.name.as_str())
            .collect();
        assert_eq!(
            named_names,
            vec!["Synthetic Cabin List", "Synthetic Daypack List"]
        );
        let text = serde_json::to_string(&page).unwrap();
        assert!(!text.contains("Synthetic rain jacket"));
        assert!(!text.contains("Synthetic flashlight"));
        assert!(!text.contains("\"packed\""));
        assert!(!text.contains("\"qt\""));
    }

    #[test]
    fn checklist_metadata_lists_default_and_named_without_entries() {
        let (default, named) = checklist_fixture();
        let page = project_checklist_metadata(default, named);
        assert_eq!(page.total, 3);
        assert_eq!(page.items[0].entry_count, 2);
        let text = serde_json::to_string(&page).unwrap();
        assert!(!text.contains("Synthetic passport check"));
        assert!(!text.contains("Synthetic water plants"));
    }

    #[test]
    fn default_and_named_stores_filter_and_page_independently() {
        let (default, named) = packing_fixture();
        let default_page = project_packing_entries(default, &packing_input(None)).unwrap();
        assert_eq!(
            default_page.items.iter().map(|e| e.id).collect::<Vec<_>>(),
            vec![801, 802]
        );
        let named_entries = named.into_iter().find(|list| list.id == 811).unwrap().items;
        let named_page = project_packing_entries(named_entries, &packing_input(Some(811))).unwrap();
        assert_eq!(named_page.total, 1);
        assert_eq!(
            named_page.items[0].text.as_deref(),
            Some("Synthetic flashlight")
        );

        let mut filter = packing_input(None);
        filter.only_unpacked = true;
        let page = project_packing_entries(
            serde_json::from_value(
                serde_json::from_str::<Value>(include_str!("../../test/fixtures/packing.json"))
                    .unwrap()["default_entries"]
                    .clone(),
            )
            .unwrap(),
            &filter,
        )
        .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 801);

        let mut filter = packing_input(None);
        filter.text_contains = Some("CHARGER".into());
        let page = project_packing_entries(
            serde_json::from_value(
                serde_json::from_str::<Value>(include_str!("../../test/fixtures/packing.json"))
                    .unwrap()["default_entries"]
                    .clone(),
            )
            .unwrap(),
            &filter,
        )
        .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 802);

        let (default_checks, _) = checklist_fixture();
        let mut filter = checklist_input(None);
        filter.only_unchecked = true;
        let page = project_checklist_entries(default_checks, &filter).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 832);
    }

    #[test]
    fn empty_stores_are_valid_and_returned_with_zero_entries() {
        let empty_page = project_packing_entries(vec![], &packing_input(None)).unwrap();
        assert_eq!(empty_page.total, 0);
        assert!(empty_page.items.is_empty());
        assert!(!empty_page.has_more);
    }
}
