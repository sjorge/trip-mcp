use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use reqwest::Client;
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::Mutex;

use crate::config::Auth;
use crate::trip::client::BaseUrl;
use crate::trip::error::{parse_api_error_detail, TripError};

const REFRESH_SKEW_SECS: u64 = 60;

#[derive(Clone)]
struct CachedAccess {
    token: String,
    expires_at: Option<u64>,
    generation: u64,
}

#[derive(Default)]
struct LoginState {
    access: Option<CachedAccess>,
    refresh_token: Option<SecretString>,
    generation: u64,
}

enum AuthMode {
    ApiToken(SecretString),
    Login {
        username: String,
        password: SecretString,
    },
}

/// Per-request authorization header material. Never derive `Debug` or log it.
pub(crate) struct AuthHeader {
    pub name: &'static str,
    pub value: String,
    /// Present for password-login sessions so a 401 can trigger one refresh/replay.
    pub generation: Option<u64>,
}

/// Token provider with login caching and single-flight refresh/re-login.
///
/// One `Mutex<LoginState>` serializes refresh/login work: concurrent callers
/// that need a new token wait for the first refresh and reuse its result
/// instead of issuing duplicate refresh/login requests.
pub(crate) struct AuthManager {
    mode: AuthMode,
    http: Client,
    base: BaseUrl,
    state: Mutex<LoginState>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LoginResponse {
    Tokens {
        access_token: String,
        refresh_token: String,
    },
    PendingTotp {
        #[allow(dead_code)]
        pending_code: String,
        #[allow(dead_code)]
        username: String,
    },
}

#[derive(Deserialize)]
struct RefreshResponse {
    access_token: String,
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

/// Decode the JWT payload `exp` claim only as a cache hint.
pub(crate) fn decode_jwt_exp(token: &str) -> Option<u64> {
    let payload = token.split('.').nth(1)?;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    value.get("exp")?.as_u64()
}

fn needs_refresh(access: &CachedAccess, now: u64) -> bool {
    access
        .expires_at
        .is_some_and(|expires_at| now.saturating_add(REFRESH_SKEW_SECS) >= expires_at)
}

impl CachedAccess {
    fn new(token: String, generation: u64) -> Self {
        let expires_at = decode_jwt_exp(&token);
        Self {
            token,
            expires_at,
            generation,
        }
    }
}

impl AuthManager {
    pub(crate) fn new(auth: &Auth, http: Client, base: BaseUrl) -> Self {
        let mode = match auth {
            Auth::ApiToken(token) => AuthMode::ApiToken(token.clone()),
            Auth::Login { username, password } => AuthMode::Login {
                username: username.clone(),
                password: password.clone(),
            },
        };
        Self {
            mode,
            http,
            base,
            state: Mutex::new(LoginState::default()),
        }
    }

    /// Produce the authorization header for a request, logging in or refreshing
    /// proactively if needed.
    pub(crate) async fn authorization(&self) -> Result<AuthHeader, TripError> {
        match &self.mode {
            AuthMode::ApiToken(token) => Ok(AuthHeader {
                name: "X-Api-Token",
                value: token.expose_secret().to_string(),
                generation: None,
            }),
            AuthMode::Login { .. } => {
                let mut guard = self.state.lock().await;
                let valid = guard
                    .access
                    .as_ref()
                    .filter(|access| !needs_refresh(access, now_unix()))
                    .cloned();
                if let Some(access) = valid {
                    return Ok(Self::bearer_header(&access));
                }
                self.refresh_or_login_locked(&mut guard).await?;
                let access = guard
                    .access
                    .as_ref()
                    .expect("refresh_or_login_locked sets access token");
                Ok(Self::bearer_header(access))
            }
        }
    }

    /// After a 401, perform one single-flight refresh (falling back to login)
    /// unless another caller has already refreshed this generation.
    pub(crate) async fn refresh_after_401(
        &self,
        failed_generation: u64,
    ) -> Result<AuthHeader, TripError> {
        if matches!(self.mode, AuthMode::ApiToken(_)) {
            return self.authorization().await;
        }

        let mut guard = self.state.lock().await;
        if let Some(access) = guard.access.as_ref() {
            if access.generation != failed_generation && !needs_refresh(access, now_unix()) {
                return Ok(Self::bearer_header(access));
            }
        }
        self.refresh_or_login_locked(&mut guard).await?;
        let access = guard
            .access
            .as_ref()
            .expect("refresh_or_login_locked sets access token");
        Ok(Self::bearer_header(access))
    }

    fn bearer_header(access: &CachedAccess) -> AuthHeader {
        AuthHeader {
            name: "Authorization",
            value: format!("Bearer {}", access.token),
            generation: Some(access.generation),
        }
    }

    async fn refresh_or_login_locked(&self, state: &mut LoginState) -> Result<(), TripError> {
        let old_generation = state.generation;
        let old_refresh = state.refresh_token.clone();

        if let Some(refresh_token) = old_refresh {
            match self.call_refresh(refresh_token.expose_secret()).await {
                Ok(access_token) => {
                    let generation = old_generation + 1;
                    state.generation = generation;
                    state.access = Some(CachedAccess::new(access_token, generation));
                    return Ok(());
                }
                Err(_) => {
                    // Fall through to full login. A failed refresh must not leave
                    // the client stuck with an unusable cached session.
                }
            }
        }

        let (access_token, refresh_token) = self.call_login().await?;
        let generation = old_generation + 1;
        state.generation = generation;
        state.access = Some(CachedAccess::new(access_token, generation));
        state.refresh_token = Some(SecretString::from(refresh_token));
        Ok(())
    }

    async fn call_login(&self) -> Result<(String, String), TripError> {
        let (username, password) = match &self.mode {
            AuthMode::Login { username, password } => (username.as_str(), password.expose_secret()),
            AuthMode::ApiToken(_) => {
                return Err(TripError::Auth(
                    "login requested while API token auth is active".to_string(),
                ))
            }
        };
        let url = self.base.join(&["api", "auth", "login"], &[])?;
        let response = self
            .http
            .post(url)
            .json(&json!({ "username": username, "password": password }))
            .send()
            .await
            .map_err(TripError::from_reqwest)?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            return Err(TripError::Api {
                status,
                detail: parse_api_error_detail(&body),
            });
        }

        let body = response.text().await.map_err(TripError::from_reqwest)?;
        let parsed: LoginResponse = serde_json::from_str(&body)
            .map_err(|err| TripError::Decode(format!("login response: {err}")))?;
        match parsed {
            LoginResponse::Tokens {
                access_token,
                refresh_token,
            } => Ok((access_token, refresh_token)),
            LoginResponse::PendingTotp { .. } => Err(TripError::TotpRequired),
        }
    }

    async fn call_refresh(&self, refresh_token: &str) -> Result<String, TripError> {
        let url = self.base.join(&["api", "auth", "refresh"], &[])?;
        let response = self
            .http
            .post(url)
            .json(&json!({ "refresh_token": refresh_token }))
            .send()
            .await
            .map_err(TripError::from_reqwest)?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            return Err(TripError::Api {
                status,
                detail: parse_api_error_detail(&body),
            });
        }

        let body = response.text().await.map_err(TripError::from_reqwest)?;
        let parsed: RefreshResponse = serde_json::from_str(&body)
            .map_err(|err| TripError::Decode(format!("refresh response: {err}")))?;
        Ok(parsed.access_token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_jwt_exp_and_returns_none_for_non_jwt() {
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(r#"{"sub":"owner","exp":1893456000}"#);
        let token = format!("header.{payload}.signature");
        assert_eq!(decode_jwt_exp(&token), Some(1_893_456_000));
        assert_eq!(decode_jwt_exp("not-a-jwt"), None);
    }

    #[test]
    fn refresh_skew_detects_near_expiry() {
        let access = CachedAccess {
            token: "t".into(),
            expires_at: Some(1_000),
            generation: 1,
        };
        assert!(!needs_refresh(&access, 900));
        assert!(needs_refresh(&access, 940));
        assert!(needs_refresh(&access, 1_000));
    }
}
