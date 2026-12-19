mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use secrecy::SecretString;
use serde_json::{json, Value};

use common::mock_http::{MockReply, MockServer};
use trip_mcp::config::{Auth, Config, Mode};
use trip_mcp::trip::client::TripClient;
use trip_mcp::trip::error::{ApiErrorDetail, TripError};

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn jwt_with_exp(exp: u64) -> String {
    let header =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(format!(r#"{{"sub":"owner","exp":{exp}}}"#));
    format!("{header}.{payload}.synthetic-signature")
}

fn test_config(base_url: &str, auth: Auth) -> Config {
    Config {
        mode: Mode::Stdio,
        api_url: base_url.trim_end_matches('/').to_string(),
        auth,
        read_only: false,
        log_filter: "trip_mcp=warn".to_string(),
        warnings: Vec::new(),
    }
}

fn login_config(base_url: &str) -> Config {
    test_config(
        base_url,
        Auth::Login {
            username: "owner".to_string(),
            password: SecretString::from("pw-secret"),
        },
    )
}

fn token_config(base_url: &str) -> Config {
    test_config(base_url, Auth::ApiToken(SecretString::from("token-secret")))
}

#[tokio::test]
async fn api_token_header_exact_url_subpath_and_percent_encoding() {
    let server = MockServer::start(|req, _| {
        if req.path == "/proxy/trip/api/places/a%20b%2Fc?q=hello+world&limit=5" {
            MockReply::json(200, json!([{"ok": true}]))
        } else {
            MockReply::text(404, r#"{"detail":"Not found"}"#)
        }
    })
    .await;
    let config = token_config(&format!("{}/proxy/trip", server.base_url()));
    let client = TripClient::new(&config).unwrap();
    let value: Value = client
        .get_json(
            &["api", "places", "a b/c"],
            &[("q", "hello world".to_string()), ("limit", "5".to_string())],
        )
        .await
        .unwrap();
    assert_eq!(value, json!([{"ok": true}]));

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(
        requests[0].path,
        "/proxy/trip/api/places/a%20b%2Fc?q=hello+world&limit=5"
    );
    assert_eq!(
        requests[0].headers.get("x-api-token").map(String::as_str),
        Some("token-secret")
    );
    assert!(!requests[0].headers.contains_key("authorization"));
}

#[tokio::test]
async fn login_caches_access_token_and_sends_exact_login_body() {
    let login_calls = Arc::new(AtomicUsize::new(0));
    let login_calls_handler = login_calls.clone();
    let access = jwt_with_exp(now_unix() + 3600);
    let access_handler = access.clone();
    let server = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/auth/login" => {
            login_calls_handler.fetch_add(1, Ordering::SeqCst);
            MockReply::json(
                200,
                json!({"access_token": access_handler, "refresh_token": "refresh-1"}),
            )
        }
        "/api/trips" => MockReply::json(200, json!([])),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let client = TripClient::new(&login_config(&server.base_url())).unwrap();
    let first: Value = client.get_json_simple(&["api", "trips"]).await.unwrap();
    let second: Value = client.get_json_simple(&["api", "trips"]).await.unwrap();
    assert_eq!(first, json!([]));
    assert_eq!(second, json!([]));

    let requests = server.requests();
    assert_eq!(login_calls.load(Ordering::SeqCst), 1);
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api/auth/login");
    assert_eq!(
        requests[0].json_body(),
        json!({"username": "owner", "password": "pw-secret"})
    );
    for request in &requests[1..] {
        assert_eq!(request.method, "GET");
        assert_eq!(
            request.headers.get("authorization").map(String::as_str),
            Some(format!("Bearer {access}").as_str())
        );
        assert!(!request.headers.contains_key("x-api-token"));
    }
}

#[tokio::test]
async fn access_token_is_refreshed_before_expiry_using_exp_cache_hint() {
    let login_calls = Arc::new(AtomicUsize::new(0));
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let near = jwt_with_exp(now_unix() + 30);
    let fresh = jwt_with_exp(now_unix() + 3600);
    let near_handler = near.clone();
    let fresh_handler = fresh.clone();
    let login_handler = login_calls.clone();
    let refresh_handler = refresh_calls.clone();
    let server = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/auth/login" => {
            login_handler.fetch_add(1, Ordering::SeqCst);
            MockReply::json(
                200,
                json!({"access_token": near_handler, "refresh_token": "refresh-1"}),
            )
        }
        "/api/auth/refresh" => {
            refresh_handler.fetch_add(1, Ordering::SeqCst);
            MockReply::json(200, json!({"access_token": fresh_handler}))
        }
        "/api/trips" => MockReply::json(200, json!([])),
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let client = TripClient::new(&login_config(&server.base_url())).unwrap();
    let _: Value = client.get_json_simple(&["api", "trips"]).await.unwrap();
    let _: Value = client.get_json_simple(&["api", "trips"]).await.unwrap();

    let requests = server.requests();
    let paths: Vec<&str> = requests.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "/api/auth/login",
            "/api/trips",
            "/api/auth/refresh",
            "/api/trips"
        ]
    );
    assert_eq!(login_calls.load(Ordering::SeqCst), 1);
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        requests[2].json_body(),
        json!({"refresh_token": "refresh-1"})
    );
    assert_eq!(
        requests[1].headers.get("authorization").map(String::as_str),
        Some(format!("Bearer {near}").as_str())
    );
    assert_eq!(
        requests[3].headers.get("authorization").map(String::as_str),
        Some(format!("Bearer {fresh}").as_str())
    );
}

#[tokio::test]
async fn concurrent_login_and_refresh_are_single_flight() {
    let login_calls = Arc::new(AtomicUsize::new(0));
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let api_calls = Arc::new(AtomicUsize::new(0));
    let token1 = jwt_with_exp(now_unix() + 3600);
    let token2 = jwt_with_exp(now_unix() + 7200);
    let token1_login = token1.clone();
    let token2_refresh = token2.clone();
    let token2_api = token2.clone();
    let login_handler = login_calls.clone();
    let refresh_handler = refresh_calls.clone();
    let api_handler = api_calls.clone();

    let server = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/auth/login" => {
            login_handler.fetch_add(1, Ordering::SeqCst);
            MockReply::json(
                200,
                json!({"access_token": token1_login, "refresh_token": "refresh-1"}),
            )
        }
        "/api/auth/refresh" => {
            refresh_handler.fetch_add(1, Ordering::SeqCst);
            MockReply::json(200, json!({"access_token": token2_refresh}))
                .with_delay(Duration::from_millis(100))
        }
        "/api/trips" => {
            api_handler.fetch_add(1, Ordering::SeqCst);
            if req.headers.get("authorization").map(String::as_str)
                == Some(format!("Bearer {token2_api}").as_str())
            {
                MockReply::json(200, json!({"ok": true}))
            } else {
                MockReply::text(401, r#"{"detail":"Invalid Token"}"#)
            }
        }
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let client = Arc::new(TripClient::new(&login_config(&server.base_url())).unwrap());
    let c1 = client.clone();
    let c2 = client.clone();
    let (r1, r2) = tokio::join!(
        async move { c1.get_json_simple::<Value>(&["api", "trips"]).await },
        async move { c2.get_json_simple::<Value>(&["api", "trips"]).await }
    );
    assert_eq!(r1.unwrap(), json!({"ok": true}));
    assert_eq!(r2.unwrap(), json!({"ok": true}));
    assert_eq!(login_calls.load(Ordering::SeqCst), 1);
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(api_calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn refresh_failure_falls_back_to_login_and_retries_once() {
    let login_calls = Arc::new(AtomicUsize::new(0));
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let api_calls = Arc::new(AtomicUsize::new(0));
    let token1 = jwt_with_exp(now_unix() + 3600);
    let token2 = jwt_with_exp(now_unix() + 7200);
    let login_handler = login_calls.clone();
    let refresh_handler = refresh_calls.clone();
    let api_handler = api_calls.clone();
    let token1_login = token1.clone();
    let token2_login = token2.clone();
    let token2_api = token2.clone();

    let server = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/auth/login" => {
            let n = login_handler.fetch_add(1, Ordering::SeqCst);
            let access = if n == 0 { &token1_login } else { &token2_login };
            MockReply::json(
                200,
                json!({"access_token": access, "refresh_token": format!("refresh-{n}")}),
            )
        }
        "/api/auth/refresh" => {
            refresh_handler.fetch_add(1, Ordering::SeqCst);
            MockReply::text(401, r#"{"detail":"Invalid Token"}"#)
        }
        "/api/trips" => {
            api_handler.fetch_add(1, Ordering::SeqCst);
            if req.headers.get("authorization").map(String::as_str)
                == Some(format!("Bearer {token2_api}").as_str())
            {
                MockReply::json(200, json!([]))
            } else {
                MockReply::text(401, r#"{"detail":"Invalid Token"}"#)
            }
        }
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let client = TripClient::new(&login_config(&server.base_url())).unwrap();
    let value: Value = client.get_json_simple(&["api", "trips"]).await.unwrap();
    assert_eq!(value, json!([]));
    assert_eq!(login_calls.load(Ordering::SeqCst), 2);
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(api_calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn auth_driven_401_replay_replays_mutation_once_with_same_body() {
    let token1 = jwt_with_exp(now_unix() + 3600);
    let token2 = jwt_with_exp(now_unix() + 7200);
    let token1_login = token1.clone();
    let token2_refresh = token2.clone();
    let token2_api = token2.clone();
    let server = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/auth/login" => MockReply::json(
            200,
            json!({"access_token": token1_login, "refresh_token": "refresh-1"}),
        ),
        "/api/auth/refresh" => MockReply::json(200, json!({"access_token": token2_refresh})),
        "/api/places" => {
            if req.headers.get("authorization").map(String::as_str)
                == Some(format!("Bearer {token2_api}").as_str())
            {
                MockReply::json(200, json!({"id": 1}))
            } else {
                MockReply::text(401, r#"{"detail":"Invalid Token"}"#)
            }
        }
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let client = TripClient::new(&login_config(&server.base_url())).unwrap();
    let created: Value = client
        .post_json(&["api", "places"], &json!({"name": "Synthetic"}))
        .await
        .unwrap();
    assert_eq!(created, json!({"id": 1}));

    let requests = server.requests();
    let places: Vec<_> = requests
        .iter()
        .filter(|r| r.path == "/api/places")
        .collect();
    assert_eq!(places.len(), 2);
    assert_eq!(places[0].json_body(), places[1].json_body());
    assert_eq!(places[0].json_body(), json!({"name": "Synthetic"}));
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.path == "/api/auth/refresh")
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.path == "/api/auth/login")
            .count(),
        1
    );
}

#[tokio::test]
async fn api_token_401_is_not_retried_and_preserved() {
    let server =
        MockServer::start(|_, _| MockReply::text(401, r#"{"detail":"Invalid Token"}"#)).await;
    let client = TripClient::new(&token_config(&server.base_url())).unwrap();
    let err = client
        .get_json_simple::<Value>(&["api", "trips"])
        .await
        .unwrap_err();
    assert!(err.is_unauthorized());
    assert_eq!(err.status(), Some(401));
    assert_eq!(err.code(), "unauthorized");
    assert!(err.to_string().contains("Invalid Token"));
    assert_eq!(server.request_count(), 1);
}

#[tokio::test]
async fn not_found_is_preserved_without_retry() {
    let server = MockServer::start(|req, _| {
        assert_eq!(req.path, "/api/trips/999");
        MockReply::text(404, r#"{"detail":"Not found"}"#)
    })
    .await;
    let client = TripClient::new(&token_config(&server.base_url())).unwrap();
    let err = client
        .get_json_simple::<Value>(&["api", "trips", "999"])
        .await
        .unwrap_err();
    assert!(err.is_not_found());
    assert_eq!(err.status(), Some(404));
    assert_eq!(err.code(), "not_found");
    match err.detail() {
        Some(ApiErrorDetail::Message(message)) => assert_eq!(message, "Not found"),
        other => panic!("unexpected detail: {other:?}"),
    }
    assert_eq!(server.request_count(), 1);
}

#[tokio::test]
async fn validation_list_detail_is_typed_without_echoing_input() {
    let server = MockServer::start(|_, _| {
        MockReply::text(
            422,
            r#"{"detail":[{"type":"string_type","loc":["body","links",0],"msg":"Input should be a valid string","input":{"secret":"do-not-echo"}}]}"#,
        )
    })
    .await;
    let client = TripClient::new(&token_config(&server.base_url())).unwrap();
    let err = client
        .post_json::<_, Value>(&["api", "places"], &json!({"links": [{"x": 1}]}))
        .await
        .unwrap_err();
    assert_eq!(err.status(), Some(422));
    assert_eq!(err.code(), "validation_error");
    let issues = err.validation_issues().expect("validation issues");
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].kind, "string_type");
    assert_eq!(issues[0].loc[0], json!("body"));
    assert!(!err.to_string().contains("do-not-echo"));
    assert_eq!(server.request_count(), 1);
}

#[tokio::test]
async fn totp_pending_login_maps_to_clear_error_without_retry() {
    let server = MockServer::start(|req, _| {
        assert_eq!(req.path, "/api/auth/login");
        MockReply::json(
            200,
            json!({"pending_code": "synthetic-pending", "username": "owner"}),
        )
    })
    .await;
    let client = TripClient::new(&login_config(&server.base_url())).unwrap();
    let err = client
        .get_json_simple::<Value>(&["api", "trips"])
        .await
        .unwrap_err();
    assert!(matches!(err, TripError::TotpRequired));
    let message = err.to_string();
    assert!(message.contains("TOTP"));
    assert!(message.contains("API token"));
    assert_eq!(err.code(), "totp_required");
    assert_eq!(server.request_count(), 1);
}

#[tokio::test]
async fn invalid_login_credentials_return_api_error() {
    let server =
        MockServer::start(|_, _| MockReply::text(401, r#"{"detail":"Invalid credentials"}"#)).await;
    let client = TripClient::new(&login_config(&server.base_url())).unwrap();
    let err = client
        .get_json_simple::<Value>(&["api", "trips"])
        .await
        .unwrap_err();
    assert_eq!(err.status(), Some(401));
    assert!(err.to_string().contains("Invalid credentials"));
    assert_eq!(server.request_count(), 1);
}

#[tokio::test]
async fn mutation_500_is_not_retried_and_body_is_exact() {
    let server = MockServer::start(|req, _| {
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/api/places");
        let body = req.json_body();
        assert_eq!(body["name"], "Synthetic");
        assert!(!body.as_object().unwrap().contains_key("notes"));
        MockReply::text(500, r#"{"detail":"Failed to create"}"#)
    })
    .await;
    let client = TripClient::new(&token_config(&server.base_url())).unwrap();
    let err = client
        .post_json::<_, Value>(&["api", "places"], &json!({"name": "Synthetic"}))
        .await
        .unwrap_err();
    assert_eq!(err.status(), Some(500));
    assert_eq!(err.code(), "trip_api_error");
    assert_eq!(server.request_count(), 1);
    let requests = server.requests();
    assert_eq!(
        requests[0].headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
}

#[tokio::test]
async fn refresh_replay_still_401_returns_error_without_infinite_retry() {
    let login_calls = Arc::new(AtomicUsize::new(0));
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let api_calls = Arc::new(AtomicUsize::new(0));
    let token1 = jwt_with_exp(now_unix() + 3600);
    let token2 = jwt_with_exp(now_unix() + 7200);
    let login_handler = login_calls.clone();
    let refresh_handler = refresh_calls.clone();
    let api_handler = api_calls.clone();
    let server = MockServer::start(move |req, _| match req.path.as_str() {
        "/api/auth/login" => {
            login_handler.fetch_add(1, Ordering::SeqCst);
            MockReply::json(
                200,
                json!({"access_token": token1, "refresh_token": "refresh-1"}),
            )
        }
        "/api/auth/refresh" => {
            refresh_handler.fetch_add(1, Ordering::SeqCst);
            MockReply::json(200, json!({"access_token": token2}))
        }
        "/api/trips" => {
            api_handler.fetch_add(1, Ordering::SeqCst);
            MockReply::text(401, r#"{"detail":"Invalid Token"}"#)
        }
        _ => MockReply::text(404, r#"{"detail":"Not found"}"#),
    })
    .await;

    let client = TripClient::new(&login_config(&server.base_url())).unwrap();
    let err = client
        .get_json_simple::<Value>(&["api", "trips"])
        .await
        .unwrap_err();
    assert_eq!(err.status(), Some(401));
    assert_eq!(login_calls.load(Ordering::SeqCst), 1);
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(api_calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn mutation_timeout_is_not_retried() {
    let server = MockServer::start(|_, _| {
        MockReply::json(200, json!({"id": 1})).with_delay(Duration::from_millis(250))
    })
    .await;
    let config = token_config(&server.base_url());
    let client = TripClient::with_timeout(&config, Duration::from_millis(50)).unwrap();
    let err = client
        .post_json::<_, Value>(&["api", "places"], &json!({"name": "Synthetic"}))
        .await
        .unwrap_err();
    assert!(
        matches!(err, TripError::Timeout),
        "unexpected error: {err:?}"
    );
    assert_eq!(err.code(), "timeout");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.request_count(), 1);
}
