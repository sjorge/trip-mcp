use std::time::Duration;

use reqwest::{Client, Method, Response};
use serde::de::DeserializeOwned;
use serde::Serialize;
use url::Url;

use crate::config::Config;
use crate::trip::auth::AuthManager;
use crate::trip::error::{parse_api_error_detail, TripError};

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Base URL wrapper that preserves reverse-proxy subpaths and percent-encodes
/// each appended path segment.
#[derive(Clone)]
pub(crate) struct BaseUrl {
    base: Url,
}

impl BaseUrl {
    pub(crate) fn parse(raw: &str) -> Result<Self, TripError> {
        let base = Url::parse(raw).map_err(|err| TripError::Url(err.to_string()))?;
        if !matches!(base.scheme(), "http" | "https") || base.host_str().is_none() {
            return Err(TripError::Url(
                "base URL must be an absolute http(s) URL".to_string(),
            ));
        }
        Ok(Self { base })
    }

    pub(crate) fn join(
        &self,
        segments: &[&str],
        query: &[(&str, String)],
    ) -> Result<Url, TripError> {
        let mut url = self.base.clone();
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|()| TripError::Url("base URL cannot have a path".to_string()))?;
            path.pop_if_empty();
            for segment in segments {
                path.push(segment);
            }
        }
        if !query.is_empty() {
            url.query_pairs_mut()
                .extend_pairs(query.iter().map(|(key, value)| (*key, value.as_str())));
        }
        Ok(url)
    }
}

/// Raw response bytes plus selected download metadata headers.
#[derive(Debug, Clone)]
pub struct RawResponse {
    pub bytes: Vec<u8>,
    pub content_type: Option<String>,
    pub content_disposition: Option<String>,
}

/// Shared pooled TRIP HTTP client. Domain API modules use its typed helpers and
/// never create their own HTTP clients.
pub struct TripClient {
    http: Client,
    base: BaseUrl,
    auth: AuthManager,
}

impl TripClient {
    pub fn new(config: &Config) -> Result<Self, TripError> {
        Self::with_timeout(config, DEFAULT_REQUEST_TIMEOUT)
    }

    /// Construct a client with a custom request timeout (used by tests).
    pub fn with_timeout(config: &Config, timeout: Duration) -> Result<Self, TripError> {
        let base = BaseUrl::parse(&config.api_url)?;
        let http = Client::builder()
            .connect_timeout(DEFAULT_CONNECT_TIMEOUT.min(timeout))
            .timeout(timeout)
            .build()
            .map_err(TripError::from_reqwest)?;
        let auth = AuthManager::new(&config.auth, http.clone(), base.clone());
        Ok(Self { http, base, auth })
    }

    pub async fn get_json<T: DeserializeOwned>(
        &self,
        segments: &[&str],
        query: &[(&str, String)],
    ) -> Result<T, TripError> {
        let response = self
            .send_request(Method::GET, segments, query, None)
            .await?;
        decode_json(response).await
    }

    pub async fn get_json_simple<T: DeserializeOwned>(
        &self,
        segments: &[&str],
    ) -> Result<T, TripError> {
        self.get_json(segments, &[]).await
    }

    pub async fn get_bytes(
        &self,
        segments: &[&str],
        query: &[(&str, String)],
    ) -> Result<RawResponse, TripError> {
        let response = self
            .send_request(Method::GET, segments, query, None)
            .await?;
        let content_type = header_string(&response, reqwest::header::CONTENT_TYPE);
        let content_disposition = header_string(&response, reqwest::header::CONTENT_DISPOSITION);
        let bytes = response
            .bytes()
            .await
            .map_err(TripError::from_reqwest)?
            .to_vec();
        Ok(RawResponse {
            bytes,
            content_type,
            content_disposition,
        })
    }

    pub async fn post_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        segments: &[&str],
        body: &B,
    ) -> Result<T, TripError> {
        let body = serde_json::to_value(body).map_err(|err| TripError::Encode(err.to_string()))?;
        let response = self
            .send_request(Method::POST, segments, &[], Some(body))
            .await?;
        decode_json(response).await
    }

    pub async fn post_empty<T: DeserializeOwned>(&self, segments: &[&str]) -> Result<T, TripError> {
        let response = self.send_request(Method::POST, segments, &[], None).await?;
        decode_json(response).await
    }

    pub async fn put_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        segments: &[&str],
        body: &B,
    ) -> Result<T, TripError> {
        let body = serde_json::to_value(body).map_err(|err| TripError::Encode(err.to_string()))?;
        let response = self
            .send_request(Method::PUT, segments, &[], Some(body))
            .await?;
        decode_json(response).await
    }

    pub async fn delete_unit(&self, segments: &[&str]) -> Result<(), TripError> {
        let _ = self
            .send_request(Method::DELETE, segments, &[], None)
            .await?;
        Ok(())
    }

    async fn send_request(
        &self,
        method: Method,
        segments: &[&str],
        query: &[(&str, String)],
        body: Option<serde_json::Value>,
    ) -> Result<Response, TripError> {
        let url = self.base.join(segments, query)?;
        let auth = self.auth.authorization().await?;

        let build = || {
            let mut builder = self.http.request(method.clone(), url.clone());
            if let Some(body) = &body {
                builder = builder.json(body);
            }
            builder
        };

        let response = build()
            .header(auth.name, auth.value)
            .send()
            .await
            .map_err(TripError::from_reqwest)?;

        // only a 401 on an authenticated login session triggers one single-flight
        // refresh/re-login and replay. API-token 401s are returned as-is and no
        // mutation is ever retried on timeout/5xx.
        let response = if response.status().as_u16() == 401 {
            if let Some(failed_generation) = auth.generation {
                let fresh = self.auth.refresh_after_401(failed_generation).await?;
                build()
                    .header(fresh.name, fresh.value)
                    .send()
                    .await
                    .map_err(TripError::from_reqwest)?
            } else {
                response
            }
        } else {
            response
        };

        if response.status().is_success() {
            Ok(response)
        } else {
            Err(error_from_response(response).await)
        }
    }
}

fn header_string(response: &Response, name: reqwest::header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

async fn decode_json<T: DeserializeOwned>(response: Response) -> Result<T, TripError> {
    let bytes = response.bytes().await.map_err(TripError::from_reqwest)?;
    serde_json::from_slice(&bytes).map_err(|err| TripError::Decode(err.to_string()))
}

async fn error_from_response(response: Response) -> TripError {
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    TripError::Api {
        status,
        detail: parse_api_error_detail(&body),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_join_preserves_subpath_and_percent_encodes_segments() {
        let base = BaseUrl::parse("http://trip.example/proxy/trip").unwrap();
        let url = base
            .join(
                &["api", "places", "a b/c"],
                &[("q", "hello world".to_string()), ("limit", "5".to_string())],
            )
            .unwrap();
        assert_eq!(
            url.as_str(),
            "http://trip.example/proxy/trip/api/places/a%20b%2Fc?q=hello+world&limit=5"
        );
    }

    #[test]
    fn base_url_join_handles_root_base_with_trailing_slash() {
        let base = BaseUrl::parse("http://trip.example/").unwrap();
        let url = base.join(&["api", "trips", "7"], &[]).unwrap();
        assert_eq!(url.as_str(), "http://trip.example/api/trips/7");
    }
}
