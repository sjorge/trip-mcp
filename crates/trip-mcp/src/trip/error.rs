use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// One `FastAPI` validation detail entry. The raw `input` field is deliberately
/// not stored so sensitive request values can never leak into error messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationIssue {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub loc: Vec<serde_json::Value>,
    #[serde(default)]
    pub msg: String,
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let location = self
            .loc
            .iter()
            .map(|part| match part {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(".");
        if location.is_empty() {
            write!(f, "{}", self.msg)
        } else {
            write!(f, "{location}: {}", self.msg)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiErrorDetail {
    Message(String),
    Validation(Vec<ValidationIssue>),
    Other(String),
}

impl fmt::Display for ApiErrorDetail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiErrorDetail::Message(message) | ApiErrorDetail::Other(message) => {
                f.write_str(message)
            }
            ApiErrorDetail::Validation(issues) => {
                let joined = issues
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ");
                f.write_str(&joined)
            }
        }
    }
}

/// Typed TRIP client/auth error model.
#[derive(Debug, Error)]
pub enum TripError {
    #[error("TRIP request timed out")]
    Timeout,

    #[error("TRIP connection error: {0}")]
    Network(String),

    #[error("TRIP API error ({status}): {detail}")]
    Api { status: u16, detail: ApiErrorDetail },

    #[error("TRIP authentication failed: {0}")]
    Auth(String),

    #[error(
        "TOTP verification is required for this account; password login returned pending_code. Use an API token instead (TRIP_API_TOKEN / --api-token)."
    )]
    TotpRequired,

    #[error("failed to decode TRIP response: {0}")]
    Decode(String),

    #[error("failed to encode TRIP request: {0}")]
    Encode(String),

    #[error("invalid TRIP URL: {0}")]
    Url(String),
}

impl TripError {
    #[allow(clippy::needless_pass_by_value)]
    pub fn from_reqwest(err: reqwest::Error) -> Self {
        if err.is_timeout() {
            TripError::Timeout
        } else {
            TripError::Network(err.to_string())
        }
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            TripError::Api { status, .. } => Some(*status),
            _ => None,
        }
    }

    pub fn is_not_found(&self) -> bool {
        self.status() == Some(404)
    }

    pub fn is_unauthorized(&self) -> bool {
        self.status() == Some(401)
    }

    pub fn is_conflict(&self) -> bool {
        self.status() == Some(409)
    }

    pub fn detail(&self) -> Option<&ApiErrorDetail> {
        match self {
            TripError::Api { detail, .. } => Some(detail),
            _ => None,
        }
    }

    pub fn validation_issues(&self) -> Option<&[ValidationIssue]> {
        match self {
            TripError::Api {
                detail: ApiErrorDetail::Validation(issues),
                ..
            } => Some(issues),
            _ => None,
        }
    }

    /// Short, non-secret code suitable for MCP structured error payloads.
    pub fn code(&self) -> &'static str {
        match self {
            TripError::Timeout => "timeout",
            TripError::Network(_) => "network_error",
            TripError::Api { status: 400, .. } => "bad_request",
            TripError::Api { status: 401, .. } => "unauthorized",
            TripError::Api { status: 403, .. } => "forbidden",
            TripError::Api { status: 404, .. } => "not_found",
            TripError::Api { status: 409, .. } => "conflict",
            TripError::Api { status: 422, .. } => "validation_error",
            TripError::Api { .. } => "trip_api_error",
            TripError::Auth(_) => "authentication_failed",
            TripError::TotpRequired => "totp_required",
            TripError::Decode(_) => "invalid_response",
            TripError::Encode(_) => "invalid_request",
            TripError::Url(_) => "invalid_url",
        }
    }
}

/// Extract `FastAPI` `detail` whether it is a string or validation list.
pub fn parse_api_error_detail(body: &str) -> ApiErrorDetail {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return ApiErrorDetail::Other("unexpected error response".to_string());
    };
    let Some(detail) = value.get("detail") else {
        return ApiErrorDetail::Other("unexpected error response".to_string());
    };
    match detail {
        serde_json::Value::String(message) => ApiErrorDetail::Message(message.clone()),
        serde_json::Value::Array(items) => {
            let issues: Vec<ValidationIssue> = items
                .iter()
                .map(|item| {
                    let kind = item
                        .get("type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("validation_error")
                        .to_string();
                    let msg = item
                        .get("msg")
                        .and_then(|v| v.as_str())
                        .unwrap_or("invalid value")
                        .to_string();
                    let loc = item
                        .get("loc")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    ValidationIssue { kind, loc, msg }
                })
                .collect();
            if issues.is_empty() {
                ApiErrorDetail::Other("validation error".to_string())
            } else {
                ApiErrorDetail::Validation(issues)
            }
        }
        other => ApiErrorDetail::Other(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_string_detail() {
        assert_eq!(
            parse_api_error_detail(r#"{"detail":"Not found"}"#),
            ApiErrorDetail::Message("Not found".to_string())
        );
    }

    #[test]
    fn parses_validation_list_without_echoing_input() {
        let detail = parse_api_error_detail(
            r#"{"detail":[{"type":"string_type","loc":["body","links",0],"msg":"Input should be a valid string","input":{"url":"secret-ish"}}]}"#,
        );
        let ApiErrorDetail::Validation(issues) = &detail else {
            panic!("expected validation detail")
        };
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, "string_type");
        assert_eq!(issues[0].msg, "Input should be a valid string");
        assert!(detail.to_string().contains("body.links.0"));
        assert!(!detail.to_string().contains("secret-ish"));
    }

    #[test]
    fn handles_invalid_json_and_unknown_shapes() {
        assert_eq!(
            parse_api_error_detail("<html>oops</html>"),
            ApiErrorDetail::Other("unexpected error response".to_string())
        );
        assert_eq!(
            parse_api_error_detail(r#"{"detail":{"x":1}}"#),
            ApiErrorDetail::Other(r#"{"x":1}"#.to_string())
        );
    }
}
