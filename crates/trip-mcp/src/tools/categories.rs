use std::collections::HashSet;
use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tools::places::validate_image_url;
use crate::tools::registry::{register_tool, ToolContext, ToolError, ToolSpec, TripMcpServer};
use crate::tools::views::{DeletedView, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};
use crate::trip::api::places::{CategoryCreateBody, CategoryUpdateBody, CategoryWire};
use crate::trip::patch::Patch;
use crate::trip::query::{
    contains_ci, id_in_range, resolve_limit, sort_by_key_stable, validate_id_range, Page,
    QueryError,
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListCategoriesInput {
    #[serde(default)]
    #[schemars(description = "Case-insensitive substring match on category name")]
    pub name_contains: Option<String>,

    #[serde(default)]
    #[schemars(description = "Exact category IDs to include")]
    pub ids: Option<Vec<i64>>,

    #[serde(default)]
    #[schemars(description = "Inclusive minimum category ID")]
    pub id_min: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Inclusive maximum category ID")]
    pub id_max: Option<i64>,

    #[serde(default)]
    #[schemars(description = "Paging offset (default 0)")]
    pub offset: Option<usize>,

    #[serde(default)]
    #[schemars(description = "Page size (default 20, maximum 500; 0 returns totals only)")]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CategorySummary {
    pub id: i64,
    pub name: String,
    pub color: String,
}

fn project_categories(
    categories: Vec<CategoryWire>,
    input: &ListCategoriesInput,
) -> Result<Page<CategorySummary>, QueryError> {
    validate_id_range(input.id_min, input.id_max)?;
    let offset = input.offset.unwrap_or(0);
    let limit = resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)?;
    let id_set: Option<HashSet<i64>> = input.ids.as_ref().map(|ids| ids.iter().copied().collect());
    let mut summaries: Vec<CategorySummary> = categories
        .into_iter()
        .filter(|category| {
            if let Some(name) = input.name_contains.as_deref() {
                if !contains_ci(&category.name, name) {
                    return false;
                }
            }
            if let Some(ids) = id_set.as_ref() {
                if !ids.contains(&category.id) {
                    return false;
                }
            }
            id_in_range(category.id, input.id_min, input.id_max)
        })
        .map(|category| CategorySummary {
            id: category.id,
            name: category.name,
            color: category.color.unwrap_or_else(|| "#000000".to_string()),
        })
        .collect();
    sort_by_key_stable(&mut summaries, |category| {
        (category.name.clone(), category.id)
    });
    Ok(Page::from_filtered(summaries, offset, limit))
}

async fn list_categories_handler(
    context: Arc<ToolContext>,
    input: ListCategoriesInput,
) -> Result<Page<CategorySummary>, ToolError> {
    validate_id_range(input.id_min, input.id_max)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    let categories = context.client.fetch_categories().await?;
    project_categories(categories, &input).map_err(|err| ToolError::validation(err.to_string()))
}

pub fn register_read_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    register_tool(
        router,
        ToolSpec::read(
            "list_categories",
            "List place categories as compact {id,name,color} summaries with name/ID/range filters and bounded paging. total is the count matching applied filters before paging; omit filters to discover the collection-wide total, and use limit=0 for count-only totals with no items.",
        ),
        list_categories_handler,
    )
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateCategoryInput {
    #[schemars(description = "Category name")]
    pub name: String,
    #[serde(default)]
    #[schemars(description = "Color hex string (default #000000)")]
    pub color: Option<String>,
    #[serde(default)]
    #[schemars(description = "Optional image URL passthrough (no file upload)")]
    pub image_url: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateCategoryInput {
    pub category_id: i64,
    #[serde(default)]
    #[schemars(description = "Name; null rejected")]
    pub name: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Color; null resets to the default #000000")]
    pub color: Patch<String>,
    #[serde(default)]
    #[schemars(description = "Image URL; null clears image")]
    pub image_url: Patch<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteCategoryInput {
    pub category_id: i64,
}

fn category_summary(category: CategoryWire) -> CategorySummary {
    CategorySummary {
        id: category.id,
        name: category.name,
        color: category.color.unwrap_or_else(|| "#000000".to_string()),
    }
}

async fn create_category_handler(
    context: Arc<ToolContext>,
    input: CreateCategoryInput,
) -> Result<CategorySummary, ToolError> {
    if input.name.trim().is_empty() {
        return Err(ToolError::validation("name must not be empty"));
    }
    if let Some(url) = input.image_url.as_deref() {
        validate_image_url(url)?;
    }
    let category = context
        .client
        .create_category(&CategoryCreateBody {
            name: input.name,
            color: input.color,
            image: input.image_url,
        })
        .await?;
    Ok(category_summary(category))
}

async fn update_category_handler(
    context: Arc<ToolContext>,
    input: UpdateCategoryInput,
) -> Result<CategorySummary, ToolError> {
    if matches!(input.name, Patch::Null) {
        return Err(ToolError::rejected_update("name cannot be cleared"));
    }
    if let Patch::Value(url) = &input.image_url {
        validate_image_url(url)?;
    }
    let body = CategoryUpdateBody {
        name: input.name,
        color: input.color,
        image: input.image_url,
    };
    if body.is_empty() {
        return Err(ToolError::rejected_update("no update fields provided"));
    }
    let category = context
        .client
        .update_category(input.category_id, &body)
        .await?;
    Ok(category_summary(category))
}

async fn delete_category_handler(
    context: Arc<ToolContext>,
    input: DeleteCategoryInput,
) -> Result<DeletedView, ToolError> {
    context.client.delete_category(input.category_id).await?;
    Ok(DeletedView::new(input.category_id))
}

pub fn register_write_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::write(
            "create_category",
            "Create a place category with optional color and image URL passthrough. Returns the compact category summary.",
        ),
        create_category_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "update_category",
            "Update a category with patch semantics (omitted unchanged, null clears color/image). Returns the compact category summary.",
        )
        .with_idempotent(true),
        update_category_handler,
    );
    register_tool(
        router,
        ToolSpec::destructive_write(
            "delete_category",
            "Delete a category. WARNING: destructive cascade — all places in this category are also deleted. Relies on host approval.",
        ),
        delete_category_handler,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_categories() -> Vec<CategoryWire> {
        serde_json::from_str(include_str!("../../tests/fixtures/categories.json")).unwrap()
    }

    fn input() -> ListCategoriesInput {
        ListCategoriesInput {
            name_contains: None,
            ids: None,
            id_min: None,
            id_max: None,
            offset: None,
            limit: None,
        }
    }

    #[test]
    fn filters_sorts_and_keeps_compact_shape() {
        let page = project_categories(fixture_categories(), &input()).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(
            page.items.iter().map(|c| c.id).collect::<Vec<_>>(),
            vec![501, 502]
        );
        let value = serde_json::to_value(&page).unwrap();
        let keys: Vec<&str> = value["items"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys.len(), 3);
        assert!(!value.to_string().contains("favicon"));

        let mut filter = input();
        filter.name_contains = Some("FOOD".into());
        let page = project_categories(fixture_categories(), &filter).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, 502);

        let mut filter = input();
        filter.ids = Some(vec![501]);
        filter.id_min = Some(500);
        filter.id_max = Some(501);
        filter.offset = Some(0);
        filter.limit = Some(1);
        let page = project_categories(fixture_categories(), &filter).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].id, 501);

        let mut filter = input();
        filter.id_min = Some(9);
        filter.id_max = Some(1);
        assert!(matches!(
            project_categories(fixture_categories(), &filter),
            Err(QueryError::InvalidIdRange { .. })
        ));
    }
}
