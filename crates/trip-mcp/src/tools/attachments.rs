use std::any::Any;
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use base64::Engine;
use rmcp::handler::server::router::tool::ToolRouter;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tools::registry::{register_tool, ToolContext, ToolError, ToolSpec, TripMcpServer};
use crate::tools::views::{AttachmentMeta, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};
use crate::trip::api::trips::TripDetailWire;
use crate::trip::query::{contains_ci, resolve_limit, sort_by_key_stable, Page, QueryError};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListTripAttachmentsInput {
    #[schemars(description = "Trip ID")]
    pub trip_id: i64,

    #[serde(default)]
    #[schemars(description = "Case-insensitive substring match on attachment filename")]
    pub filename_contains: Option<String>,

    #[serde(default)]
    #[schemars(description = "Exact attachment IDs to include")]
    pub ids: Option<Vec<i64>>,

    #[serde(default)]
    #[schemars(description = "Paging offset (default 0)")]
    pub offset: Option<usize>,

    #[serde(default)]
    #[schemars(description = "Page size (default 20, maximum 500; 0 returns totals only)")]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetTripAttachmentInput {
    #[schemars(description = "Trip ID that owns the attachment")]
    pub trip_id: i64,

    #[schemars(
        description = "Attachment ID from list_trip_attachments items[].id or booking/item attachment metadata"
    )]
    pub attachment_id: i64,

    #[serde(default = "default_extract_text")]
    #[schemars(description = "Extract PDF text client-side and return it in text (default true)")]
    pub extract_text: bool,

    #[serde(default)]
    #[schemars(
        description = "Return raw attachment bytes as base64 in raw_base64 (default false; can produce a large response)"
    )]
    pub include_raw: bool,
}

fn default_extract_text() -> bool {
    true
}

#[derive(Debug, Serialize)]
pub struct TripAttachmentView {
    pub trip_id: i64,
    pub attachment_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    pub content_type: String,
    pub size_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_base64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_extraction_error: Option<String>,
}

fn extract_pdf_text(bytes: &[u8]) -> Result<String, String> {
    if !bytes.starts_with(b"%PDF") {
        return Err("attachment is not a PDF (missing %PDF header)".to_string());
    }
    // NOTE: PDF parsers process untrusted input; catch panics so one
    // attachment cannot abort the MCP server.
    match catch_unwind(AssertUnwindSafe(|| {
        mailrs_attachment_extract::extract_pdf_text(bytes)
    })) {
        Ok(Ok(extracted)) => Ok(extracted.text),
        Ok(Err(err)) => Err(format!("PDF text extraction failed: {err}")),
        Err(payload) => Err(format!(
            "PDF text extraction failed: {}",
            panic_payload_message(payload.as_ref())
        )),
    }
}

fn panic_payload_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "PDF parser panicked".to_string()
    }
}

fn filename_from_content_disposition(header: Option<&str>) -> Option<String> {
    let header = header?;
    let mut parts = split_header_parts(header);
    let _disposition = parts.next()?;
    let mut plain: Option<String> = None;
    let mut extended: Option<String> = None;
    for part in parts {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if key == "filename*" {
            extended = decode_extended_filename(value);
        } else if key == "filename" {
            plain = Some(unquote_header_value(value));
        }
    }
    extended.or(plain).filter(|name| !name.is_empty())
}

fn split_header_parts(header: &str) -> impl Iterator<Item = String> + '_ {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for ch in header.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' && quoted {
            current.push(ch);
            escaped = true;
        } else if ch == '"' {
            quoted = !quoted;
            current.push(ch);
        } else if ch == ';' && !quoted {
            parts.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    parts.push(current.trim().to_string());
    parts.into_iter()
}

fn unquote_header_value(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let inner = &value[1..value.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut escaped = false;
        for ch in inner.chars() {
            if escaped {
                out.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else {
                out.push(ch);
            }
        }
        if escaped {
            out.push('\\');
        }
        out
    } else {
        value.to_string()
    }
}

fn decode_extended_filename(value: &str) -> Option<String> {
    let value = unquote_header_value(value);
    let (charset, rest) = value.split_once('\'')?;
    let (_language, encoded) = rest.split_once('\'')?;
    if !charset.eq_ignore_ascii_case("utf-8") && !charset.eq_ignore_ascii_case("utf8") {
        return None;
    }
    percent_decode(encoded)
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = *bytes.get(index + 1)?;
            let low = *bytes.get(index + 2)?;
            let high = hex_value(high)?;
            let low = hex_value(low)?;
            out.push((high << 4) | low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn project_trip_attachments(
    trip: TripDetailWire,
    input: &ListTripAttachmentsInput,
) -> Result<Page<AttachmentMeta>, QueryError> {
    let offset = input.offset.unwrap_or(0);
    let limit = resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)?;
    let id_set: Option<HashSet<i64>> = input.ids.as_ref().map(|ids| ids.iter().copied().collect());
    let mut attachments: Vec<AttachmentMeta> = trip
        .attachments
        .into_iter()
        .filter(|attachment| {
            if let Some(name) = input.filename_contains.as_deref() {
                if !contains_ci(&attachment.filename, name) {
                    return false;
                }
            }
            if let Some(ids) = id_set.as_ref() {
                if !ids.contains(&attachment.id) {
                    return false;
                }
            }
            true
        })
        .map(Into::into)
        .collect();
    sort_by_key_stable(&mut attachments, |attachment| {
        (attachment.filename.clone(), attachment.id)
    });
    Ok(Page::from_filtered(attachments, offset, limit))
}

async fn list_trip_attachments_handler(
    context: Arc<ToolContext>,
    input: ListTripAttachmentsInput,
) -> Result<Page<AttachmentMeta>, ToolError> {
    resolve_limit(input.limit, DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT)
        .map_err(|err| ToolError::validation(err.to_string()))?;
    let trip = context.client.fetch_trip(input.trip_id).await?;
    project_trip_attachments(trip, &input).map_err(|err| ToolError::validation(err.to_string()))
}

async fn get_trip_attachment_handler(
    context: Arc<ToolContext>,
    input: GetTripAttachmentInput,
) -> Result<TripAttachmentView, ToolError> {
    let download = context
        .client
        .download_trip_attachment(input.trip_id, input.attachment_id)
        .await?;
    let content_type = download
        .content_type
        .unwrap_or_else(|| "application/pdf".to_string());
    let filename = filename_from_content_disposition(download.content_disposition.as_deref());
    let size_bytes = download.bytes.len();

    let mut text = None;
    let mut text_extraction_error = None;
    if input.extract_text {
        match extract_pdf_text(&download.bytes) {
            Ok(extracted) => text = Some(extracted),
            Err(message) => {
                if input.include_raw {
                    text_extraction_error = Some(message);
                } else {
                    return Err(ToolError::pdf_text_extraction_failed(format!(
                        "{message}; retry with include_raw=true and extract_text=false to retrieve the raw bytes"
                    )));
                }
            }
        }
    }

    let raw_base64 = input
        .include_raw
        .then(|| base64::engine::general_purpose::STANDARD.encode(&download.bytes));

    Ok(TripAttachmentView {
        trip_id: input.trip_id,
        attachment_id: input.attachment_id,
        filename,
        content_type,
        size_bytes,
        text,
        raw_base64,
        text_extraction_error,
    })
}

pub fn register_read_tools(router: ToolRouter<TripMcpServer>) -> ToolRouter<TripMcpServer> {
    let router = register_tool(
        router,
        ToolSpec::read(
            "list_trip_attachments",
            "List attachments for one trip as compact metadata (id, filename, file_size) with filename/ID filters and bounded paging. Pass a returned id to get_trip_attachment to download or extract it. total is the count matching applied filters before paging; omit filters to discover the trip-wide total, and use limit=0 for count-only totals with no items.",
        ),
        list_trip_attachments_handler,
    );
    register_tool(
        router,
        ToolSpec::read(
            "get_trip_attachment",
            "Read-only: retrieve an existing trip attachment (for example a booking or item PDF) identified by attachment_id from booking/item attachment metadata or list_trip_attachments, with no TRIP changes. Use only when the attachment content itself is needed. Extracts PDF text client-side by default (extract_text=true); set extract_text=false to skip parsing. Raw bytes are returned as base64 only when include_raw=true; include_raw is opt-in because it can produce a large response.",
        ),
        get_trip_attachment_handler,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_content_disposition_filenames() {
        assert_eq!(
            filename_from_content_disposition(Some(
                "attachment; filename=\"example-reservation.pdf\""
            )),
            Some("example-reservation.pdf".to_string())
        );
        assert_eq!(
            filename_from_content_disposition(Some("attachment; filename=plain.pdf")),
            Some("plain.pdf".to_string())
        );
        assert_eq!(
            filename_from_content_disposition(Some(
                "attachment; filename=\"fallback.pdf\"; filename*=UTF-8''caf%C3%A9.pdf"
            )),
            Some("café.pdf".to_string())
        );
        assert_eq!(filename_from_content_disposition(Some("attachment")), None);
        assert_eq!(filename_from_content_disposition(None), None);
    }

    #[test]
    fn rejects_non_pdf_bytes_before_extraction() {
        let error = extract_pdf_text(b"not a pdf").unwrap_err();
        assert!(error.contains("%PDF"));
    }
}
