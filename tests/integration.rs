//! Integration tests for `suyori-plugin-metadata-tvdb` against a loopback mock TVDB v4 server.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router as AxumRouter};
use http::Uri;
use serde_json::{Value, json};
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::connectrpc::client::{ClientConfig, ServiceTransport};
use suyori_contracts::connectrpc::{ConnectRpcService, ErrorCode, Protocol};
use suyori_contracts::suyori::common::v1::{
    EpisodeKind, ExternalId, MediaDomain, PageRequest, ReleaseStatus,
};
use suyori_contracts::suyori::plugin::v1::{
    BatchGetMediaMetadataRequest, GetEpisodesMetadataRequest, GetManifestRequest,
    GetMediaMetadataRequest, GetMetadataCapabilitiesRequest, GetRateLimitStatusRequest,
    MetadataPluginServiceClient, PluginCategory, PluginServiceClient, SearchMediaMetadataRequest,
};
use suyori_plugin_metadata_tvdb::{TvdbConfig, build_router};
use suyori_plugin_sdk::conformance::assert_plugin_conformance;
use tokio::net::TcpListener;

#[path = "integration/provider.rs"]
mod provider;
#[path = "integration/verify.rs"]
mod verify;
use provider::*;
struct TempSecretFile(tempfile::NamedTempFile);

impl TempSecretFile {
    fn new(contents: &str) -> Self {
        let file = tempfile::NamedTempFile::new().expect("temporary file");
        std::fs::write(file.path(), contents).expect("write credential fixture");
        Self(file)
    }
    fn file_uri(&self) -> String {
        format!("file://{}", self.0.path().display())
    }
}

#[derive(Clone)]
struct MockTvdbState {
    expected_api_key: String,
    expected_pin: Option<String>,
    login_count: Arc<AtomicU32>,
    revoke_first_token: Arc<AtomicBool>,
}

impl MockTvdbState {
    fn new(expected_api_key: &str, expected_pin: Option<&str>) -> Self {
        Self {
            expected_api_key: expected_api_key.to_owned(),
            expected_pin: expected_pin.map(ToOwned::to_owned),
            login_count: Arc::new(AtomicU32::new(0)),
            revoke_first_token: Arc::new(AtomicBool::new(false)),
        }
    }

    fn active_token(&self) -> String {
        let generation = self.login_count.load(Ordering::SeqCst);
        format!("mock-tvdb-bearer-session-{generation}")
    }
}

fn rate_limit_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("x-ratelimit-limit", HeaderValue::from_static("100"));
    headers.insert("x-ratelimit-remaining", HeaderValue::from_static("94"));
    headers.insert("x-ratelimit-reset", HeaderValue::from_static("1800000360"));
    headers
}

fn verify_bearer(
    state: &MockTvdbState,
    headers: &HeaderMap,
) -> Result<(), (StatusCode, HeaderMap, Json<Value>)> {
    let actual = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());

    if state.revoke_first_token.load(Ordering::SeqCst)
        && actual == Some("Bearer mock-tvdb-bearer-session-1")
    {
        return Err((
            StatusCode::UNAUTHORIZED,
            rate_limit_headers(),
            Json(json!({ "status": "failure", "message": "Token expired" })),
        ));
    }

    let expected = format!("Bearer {}", state.active_token());
    if actual != Some(expected.as_str()) {
        return Err((
            StatusCode::UNAUTHORIZED,
            rate_limit_headers(),
            Json(json!({ "status": "failure", "message": "Unauthorized" })),
        ));
    }
    Ok(())
}

async fn spawn_mock_tvdb(state: MockTvdbState) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback mock TVDB");
    let addr = listener.local_addr().expect("read local addr");
    let api_base = format!("http://{addr}/v4");

    let app = AxumRouter::new()
        .route("/v4/login", post(mock_login))
        .route(
            "/v4/languages",
            get(async || Json(json!({"status":"success","data":[{"id":"eng"}]}))),
        )
        .route("/v4/series/{id}/extended", get(mock_series_extended))
        .route(
            "/v4/series/{id}/episodes/default",
            get(mock_series_episodes),
        )
        .route("/v4/movies/{id}/extended", get(mock_movie_extended))
        .route("/v4/search", get(mock_search))
        .route("/v4/search/remoteid/{remote_id}", get(mock_remote_id))
        .with_state(state);

    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    (api_base, handle)
}

async fn mock_login(
    State(state): State<MockTvdbState>,
    Json(body): Json<Value>,
) -> (StatusCode, HeaderMap, Json<Value>) {
    let key = body.get("apikey").and_then(Value::as_str);
    let pin = body.get("pin").and_then(Value::as_str);
    if key != Some(state.expected_api_key.as_str()) || pin != state.expected_pin.as_deref() {
        return (
            StatusCode::UNAUTHORIZED,
            rate_limit_headers(),
            Json(json!({ "status": "failure", "message": "Invalid credentials" })),
        );
    }

    let generation = state.login_count.fetch_add(1, Ordering::SeqCst) + 1;
    let token = format!("mock-tvdb-bearer-session-{generation}");
    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({
            "status": "success",
            "data": { "token": token }
        })),
    )
}

#[tokio::test]
async fn plugin_conformance_passes_against_mock_tvdb() {
    let key_file = TempSecretFile::new("mock-tvdb-project-key-001\n");
    let state = MockTvdbState::new("mock-tvdb-project-key-001", None);
    let (api_base, handle) = spawn_mock_tvdb(state.clone()).await;

    let config = TvdbConfig::default()
        .with_api_base(api_base)
        .with_api_key_file(&key_file.file_uri())
        .expect("load TVDB API key from file://");

    assert_plugin_conformance(build_router(config))
        .await
        .expect("plugin conformance must pass");
    assert_eq!(state.login_count.load(Ordering::SeqCst), 1);

    handle.abort();
}

#[tokio::test]
async fn login_caching_series_episodes_movie_search_and_strict_anime_rejection() {
    let key_file = TempSecretFile::new("mock-tvdb-project-key-002");
    let pin_file = TempSecretFile::new("mock-subscriber-pin");
    let state = MockTvdbState::new("mock-tvdb-project-key-002", Some("mock-subscriber-pin"));
    let (api_base, handle) = spawn_mock_tvdb(state.clone()).await;

    let config = TvdbConfig::default()
        .with_api_base(api_base)
        .with_api_key_file(&key_file.file_uri())
        .expect("load key")
        .with_pin_file(&pin_file.file_uri())
        .expect("load pin");

    let router = build_router(config);
    let svc = ConnectRpcService::new(router);
    let base_uri: Uri = "http://localhost".parse().expect("valid synthetic URI");
    let client_cfg = ClientConfig::new(base_uri).with_protocol(Protocol::Connect);

    let plugin_client =
        PluginServiceClient::new(ServiceTransport::new(svc.clone()), client_cfg.clone());
    let meta_client = MetadataPluginServiceClient::new(ServiceTransport::new(svc), client_cfg);

    // Manifest verification
    let manifest = plugin_client
        .get_manifest(GetManifestRequest::default())
        .await
        .expect("get manifest")
        .into_view()
        .to_owned_message()
        .manifest
        .into_option()
        .expect("manifest present");
    assert_eq!(manifest.id, "metadata_tvdb");
    assert_eq!(manifest.license_spdx, "AGPL-3.0-or-later");
    assert_eq!(
        manifest.categories,
        vec![EnumValue::from(PluginCategory::PLUGIN_CATEGORY_METADATA)]
    );
    assert_eq!(
        manifest.supported_domains,
        vec![
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
        ]
    );

    // Metadata capabilities
    let caps = meta_client
        .get_metadata_capabilities(GetMetadataCapabilitiesRequest::default())
        .await
        .expect("get capabilities")
        .into_view()
        .to_owned_message()
        .capabilities
        .into_option()
        .expect("capabilities present");
    assert_eq!(
        caps.supported_domains,
        vec![
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
        ]
    );
    assert_eq!(caps.supported_id_providers, vec!["tvdb", "imdb", "tmdb"]);
    assert_eq!(caps.native_id_provider, "tvdb");
    assert!(caps.supports_episodes);
    assert!(caps.supports_artwork);
    assert!(caps.supports_search);

    verify::series(&meta_client).await;
    verify::episodes(&meta_client).await;
    verify::movie(&meta_client).await;
    verify::batch(&meta_client).await;
    verify::search(&meta_client).await;
    verify::anime_rejected(&meta_client).await;
    assert_eq!(
        state.login_count.load(Ordering::SeqCst),
        1,
        "bearer JWT must be cached and reused across requests"
    );

    // 9. Rate-limit tracking
    let limits = plugin_client
        .get_rate_limit_status(GetRateLimitStatusRequest::default())
        .await
        .expect("get rate limits")
        .into_view()
        .to_owned_message();
    assert_eq!(limits.buckets.len(), 1);
    assert_eq!(limits.buckets[0].limit, 100);
    assert_eq!(limits.buckets[0].remaining, 94);

    handle.abort();
}

#[tokio::test]
async fn revoked_jwt_token_triggers_relogin_and_transparent_retry() {
    let key_file = TempSecretFile::new("mock-tvdb-project-key-003");
    let state = MockTvdbState::new("mock-tvdb-project-key-003", None);
    let (api_base, handle) = spawn_mock_tvdb(state.clone()).await;

    let config = TvdbConfig::default()
        .with_api_base(api_base)
        .with_api_key_file(&key_file.file_uri())
        .expect("load key");

    let router = build_router(config);
    let svc = ConnectRpcService::new(router);
    let base_uri: Uri = "http://localhost".parse().expect("valid synthetic URI");
    let client_cfg = ClientConfig::new(base_uri).with_protocol(Protocol::Connect);
    let meta_client = MetadataPluginServiceClient::new(ServiceTransport::new(svc), client_cfg);

    // First call acquires session token #1
    let _first = meta_client
        .get_media_metadata(GetMediaMetadataRequest {
            external_id: MessageField::some(ExternalId {
                provider: "tvdb".into(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
                value: "169".into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("first fetch succeeds");
    assert_eq!(state.login_count.load(Ordering::SeqCst), 1);

    // Revoke session token #1 server-side -> next call gets 401, re-logins for token #2, retries & succeeds
    state.revoke_first_token.store(true, Ordering::SeqCst);

    let second = meta_client
        .get_media_metadata(GetMediaMetadataRequest {
            external_id: MessageField::some(ExternalId {
                provider: "tvdb".into(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
                value: "81189".into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("second fetch recovers after 401 refresh")
        .into_view()
        .to_owned_message()
        .metadata
        .into_option()
        .expect("show present");
    assert_eq!(second.release_year, Some(2008));
    assert_eq!(state.login_count.load(Ordering::SeqCst), 2);

    handle.abort();
}
