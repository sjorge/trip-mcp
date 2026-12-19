use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tools::registry::{register_tool, ToolContext, ToolError, ToolSpec, TripMcpServer};
use crate::tools::views::{DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};
use crate::trip::api::social::InvitationWire;
use crate::trip::query::{resolve_limit, sort_by_key_stable, Page, QueryError};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TripIdInput {
    pub trip_id: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BalanceEntryView {
    pub user: String,
    pub balance: f64,
    pub paid: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BalanceView {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub entries: Vec<BalanceEntryView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShareView {
    pub shared: bool,
    pub url: Option<String>,
    pub is_full_access: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListPendingInvitationsInput {
    #[serde(default)]
    #[schemars(description = "Paging offset (default 0)")]
    pub offset: Option<usize>,

    #[serde(default)]
    #[schemars(description = "Page size (default 20, maximum 500; 0 returns totals only)")]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PendingInvitationView {
    pub id: i64,
    pub name: String,
    pub currency: String,
    pub archived: bool,
    pub day_count: usize,
    pub collaborator_count: usize,
    pub invited_by: Option<String>,
    pub invited_at: Option<String>,
}

fn project_invitations(
    invitations: Vec<InvitationWire>,
    input: &ListPendingInvitationsInput,
) -> Result<Page<PendingInvitationView>, QueryError> {
    let offset = input.offset.unwrap_or(0);
    let limit = resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)?;
    let mut views: Vec<PendingInvitationView> = invitations
        .into_iter()
        .map(|invitation| PendingInvitationView {
            id: invitation.id,
            name: invitation.name,
            currency: invitation.currency.unwrap_or_default(),
            archived: invitation.archived.unwrap_or(false),
            day_count: invitation.days,
            collaborator_count: invitation.collaborators.len(),
            invited_by: invitation.invited_by,
            invited_at: invitation.invited_at,
        })
        .collect();
    sort_by_key_stable(&mut views, |invitation| {
        (
            invitation.invited_at.clone().unwrap_or_default(),
            invitation.id,
        )
    });
    Ok(Page::from_filtered(views, offset, limit))
}

async fn get_trip_balance_handler(
    context: Arc<ToolContext>,
    input: TripIdInput,
) -> Result<BalanceView, ToolError> {
    match context.client.fetch_balance(input.trip_id).await {
        Ok(balance_map) => {
            let mut entries: Vec<BalanceEntryView> = balance_map
                .into_iter()
                .map(|(user, entry)| BalanceEntryView {
                    user,
                    balance: entry.balance,
                    paid: entry.paid,
                })
                .collect();
            sort_by_key_stable(&mut entries, |entry| entry.user.clone());
            Ok(BalanceView {
                available: true,
                reason: None,
                entries,
            })
        }
        Err(err) if err.is_not_found() => Ok(BalanceView {
            available: false,
            reason: Some("not available for this trip".to_string()),
            entries: Vec::new(),
        }),
        Err(err) => Err(ToolError::from(err)),
    }
}

async fn get_trip_share_handler(
    context: Arc<ToolContext>,
    input: TripIdInput,
) -> Result<ShareView, ToolError> {
    match context.client.fetch_share_details(input.trip_id).await {
        Ok(details) => Ok(ShareView {
            shared: true,
            url: Some(details.url),
            is_full_access: details.is_full_access,
        }),
        Err(err) if err.is_not_found() => Ok(ShareView {
            shared: false,
            url: None,
            is_full_access: None,
        }),
        Err(err) => Err(ToolError::from(err)),
    }
}

async fn list_pending_invitations_handler(
    context: Arc<ToolContext>,
    input: ListPendingInvitationsInput,
) -> Result<Page<PendingInvitationView>, ToolError> {
    resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    let invitations = context.client.fetch_pending_invitations().await?;
    project_invitations(invitations, &input).map_err(|err| ToolError::validation(err.to_string()))
}

pub fn register_read_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::read(
            "get_trip_balance",
            "Get trip balance entries per member. If balance is unavailable for this trip, reports available=false explicitly instead of an ambiguous empty success.",
        ),
        get_trip_balance_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::read(
            "get_trip_share",
            "Get trip share state and share URL when shared. This is the only default tool that reveals a share URL.",
        ),
        get_trip_share_handler,
    );
    register_tool(
        router,
        ToolSpec::read(
            "list_pending_invitations",
            "List compact pending trip invitations for the current user with bounded paging. total is the count matching applied filters before paging; use limit=0 for count-only totals with no items.",
        ),
        list_pending_invitations_handler,
    )
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareTripInput {
    pub trip_id: i64,
    #[serde(default)]
    #[schemars(description = "Whether the share grants full access (default false)")]
    pub is_full_access: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InviteMemberInput {
    pub trip_id: i64,
    #[schemars(description = "Username to invite")]
    pub user: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MemberView {
    pub user: String,
    pub invited_by: Option<String>,
    pub invited_at: Option<String>,
    pub joined_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InvitationActionView {
    pub trip_id: i64,
    pub status: String,
}

async fn share_trip_handler(
    context: Arc<ToolContext>,
    input: ShareTripInput,
) -> Result<ShareView, ToolError> {
    let details = context
        .client
        .share_trip(input.trip_id, input.is_full_access)
        .await?;
    Ok(ShareView {
        shared: true,
        url: Some(details.url),
        is_full_access: details.is_full_access.or(Some(input.is_full_access)),
    })
}

async fn unshare_trip_handler(
    context: Arc<ToolContext>,
    input: TripIdInput,
) -> Result<ShareView, ToolError> {
    context.client.unshare_trip(input.trip_id).await?;
    Ok(ShareView {
        shared: false,
        url: None,
        is_full_access: None,
    })
}

async fn invite_member_handler(
    context: Arc<ToolContext>,
    input: InviteMemberInput,
) -> Result<MemberView, ToolError> {
    if input.user.trim().is_empty() {
        return Err(ToolError::validation("user must not be empty"));
    }
    let member = context
        .client
        .invite_member(input.trip_id, input.user)
        .await?;
    Ok(MemberView {
        user: member.user,
        invited_by: member.invited_by,
        invited_at: member.invited_at,
        joined_at: member.joined_at,
    })
}

async fn accept_invitation_handler(
    context: Arc<ToolContext>,
    input: TripIdInput,
) -> Result<InvitationActionView, ToolError> {
    context.client.accept_invitation(input.trip_id).await?;
    Ok(InvitationActionView {
        trip_id: input.trip_id,
        status: "accepted".to_string(),
    })
}

async fn decline_invitation_handler(
    context: Arc<ToolContext>,
    input: TripIdInput,
) -> Result<InvitationActionView, ToolError> {
    context.client.decline_invitation(input.trip_id).await?;
    Ok(InvitationActionView {
        trip_id: input.trip_id,
        status: "declined".to_string(),
    })
}

pub fn register_write_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::write(
            "share_trip",
            "Create a share link for a trip (non-destructive; returns share state, URL, and access level).",
        ),
        share_trip_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::destructive_write(
            "unshare_trip",
            "Revoke a trip's share link. Destructive; relies on host approval.",
        ),
        unshare_trip_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "invite_member",
            "Invite an existing user to a trip by username. Returns the pending member summary.",
        ),
        invite_member_handler,
    );
    let router = register_tool(
        router,
        ToolSpec::write(
            "accept_invitation",
            "Accept a pending trip invitation for the current user.",
        ),
        accept_invitation_handler,
    );
    register_tool(
        router,
        ToolSpec::destructive_write(
            "decline_invitation",
            "Decline and remove a pending trip invitation for the current user. Destructive; relies on host approval.",
        ),
        decline_invitation_handler,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trip::api::social::InvitationWire;

    #[test]
    fn pending_invitations_sort_page_and_project_compactly() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/social.json")).unwrap();
        let invitations: Vec<InvitationWire> =
            serde_json::from_value(fixture["pending_invitations"].clone()).unwrap();
        let input = ListPendingInvitationsInput {
            offset: None,
            limit: None,
        };
        let page = project_invitations(invitations, &input).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(
            page.items[0],
            PendingInvitationView {
                id: 102,
                name: "Synthetic Shared Trip".into(),
                currency: "EUR".into(),
                archived: false,
                day_count: 1,
                collaborator_count: 0,
                invited_by: Some("owner".into()),
                invited_at: Some("2026-01-03T12:00:00".into()),
            }
        );
        let text = serde_json::to_string(&page).unwrap();
        assert!(!text.contains("notes"));
        assert!(!text.contains("archival_review"));
    }

    #[test]
    fn balance_and_share_views_serialize_absence_explicitly() {
        let unavailable = BalanceView {
            available: false,
            reason: Some("not available for this trip".into()),
            entries: vec![],
        };
        let value = serde_json::to_value(&unavailable).unwrap();
        assert_eq!(value["available"], false);
        assert_eq!(value["reason"], "not available for this trip");
        assert_eq!(value["entries"], serde_json::json!([]));

        let not_shared = ShareView {
            shared: false,
            url: None,
            is_full_access: None,
        };
        assert_eq!(
            serde_json::to_value(&not_shared).unwrap(),
            serde_json::json!({"shared": false, "url": null, "is_full_access": null})
        );
    }
}
