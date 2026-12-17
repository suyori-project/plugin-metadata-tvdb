//! Integration tests for `suyori-plugin-metadata-tvdb` against a loopback mock TVDB v4 server.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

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

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempSecretFile {
    path: PathBuf,
}

impl TempSecretFile {
    fn new(contents: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "suyori-tvdb-test-secret-{}-{id}.txt",
            std::process::id()
        ));
        std::fs::write(&path, contents).expect("write temp secret file");
        Self { path }
    }

    fn file_uri(&self) -> String {
        format!("file://{}", self.path.display())
    }
}

impl Drop for TempSecretFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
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

async fn mock_series_extended(
    State(state): State<MockTvdbState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
) -> (StatusCode, HeaderMap, Json<Value>) {
    if let Err(err) = verify_bearer(&state, &headers) {
        return err;
    }
    if id != 81189 {
        return (
            StatusCode::NOT_FOUND,
            rate_limit_headers(),
            Json(json!({ "status": "failure", "message": "Not found" })),
        );
    }
    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({
            "status": "success",
            "data": {
                "id": 81189,
                "name": "Breaking Bad",
                "image": "https://artworks.thetvdb.com/banners/posters/81189-10.jpg",
                "firstAired": "2008-01-20",
                "lastAired": "2013-09-29",
                "status": { "id": 2, "name": "Ended" },
                "originalLanguage": "eng",
                "overview": "A high school chemistry teacher turns to manufacturing.",
                "averageRuntime": 47,
                "score": 92.5,
                "year": "2008",
                "genres": [
                    { "id": 1, "name": "Drama" },
                    { "id": 2, "name": "Crime" }
                ],
                "tags": [
                    { "id": 10, "name": "Albuquerque" }
                ],
                "originalNetwork": { "id": 5, "name": "AMC" },
                "companies": [
                    { "id": 8, "name": "Sony Pictures Television" }
                ],
                "remoteIds": [
                    { "id": "tt0903747", "type": 2, "sourceName": "IMDB" },
                    { "id": "1396", "type": 12, "sourceName": "TheMovieDB.com" }
                ],
                "translations": {
                    "nameTranslations": [
                        { "name": "Breaking Bad", "language": "deu" }
                    ],
                    "overviewTranslations": [
                        { "overview": "Ein Chemielehrer gerät auf Abwege.", "language": "deu" }
                    ]
                },
                "artworks": [
                    {
                        "image": "https://artworks.thetvdb.com/banners/posters/81189-10.jpg",
                        "type": 2,
                        "width": 680,
                        "height": 1000,
                        "language": "eng"
                    },
                    {
                        "image": "/banners/fanart/original/81189-1.jpg",
                        "type": 3,
                        "width": 1920,
                        "height": 1080,
                        "language": "eng"
                    }
                ]
            }
        })),
    )
}

async fn mock_series_episodes(
    State(state): State<MockTvdbState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, HeaderMap, Json<Value>) {
    if let Err(err) = verify_bearer(&state, &headers) {
        return err;
    }
    if id != 81189 {
        return (
            StatusCode::NOT_FOUND,
            rate_limit_headers(),
            Json(json!({ "status": "failure", "message": "Not found" })),
        );
    }

    let page = query.get("page").map(String::as_str).unwrap_or("0");
    if page != "0" {
        return (
            StatusCode::OK,
            rate_limit_headers(),
            Json(json!({
                "status": "success",
                "data": { "episodes": [] },
                "links": { "next": null }
            })),
        );
    }

    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({
            "status": "success",
            "data": {
                "episodes": [
                    {
                        "id": 400001,
                        "name": "Good Cop, Bad Cop",
                        "overview": "Webisode special.",
                        "aired": "2009-02-17",
                        "runtime": 4,
                        "image": "/banners/episodes/81189/400001.jpg",
                        "number": 1,
                        "absoluteNumber": 0,
                        "seasonNumber": 0
                    },
                    {
                        "id": 349232,
                        "name": "Pilot",
                        "overview": "Walter White begins a secret double life.",
                        "aired": "2008-01-20",
                        "runtime": 58,
                        "image": "https://artworks.thetvdb.com/banners/episodes/81189/349232.jpg",
                        "number": 1,
                        "absoluteNumber": 1,
                        "seasonNumber": 1
                    },
                    {
                        "id": 349233,
                        "name": "Cat's in the Bag...",
                        "overview": "Walt and Jesse clean up the aftermath.",
                        "aired": "2008-01-27",
                        "runtime": 48,
                        "image": "https://artworks.thetvdb.com/banners/episodes/81189/349233.jpg",
                        "number": 2,
                        "absoluteNumber": 2,
                        "seasonNumber": 1
                    }
                ]
            },
            "links": { "next": null }
        })),
    )
}

async fn mock_movie_extended(
    State(state): State<MockTvdbState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
) -> (StatusCode, HeaderMap, Json<Value>) {
    if let Err(err) = verify_bearer(&state, &headers) {
        return err;
    }
    if id != 169 {
        return (
            StatusCode::NOT_FOUND,
            rate_limit_headers(),
            Json(json!({ "status": "failure", "message": "Not found" })),
        );
    }
    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({
            "status": "success",
            "data": {
                "id": 169,
                "name": "The Matrix",
                "image": "https://artworks.thetvdb.com/banners/movies/169/posters/169.jpg",
                "year": "1999",
                "status": { "id": 5, "name": "Released" },
                "originalLanguage": "eng",
                "overview": "A computer hacker learns the truth about reality.",
                "runtime": 136,
                "score": 88.0,
                "first_release": { "date": "1999-03-31", "country": "usa" },
                "genres": [
                    { "id": 1, "name": "Action" },
                    { "id": 2, "name": "Science Fiction" }
                ],
                "studios": [
                    { "id": 10, "name": "Warner Bros. Pictures" }
                ],
                "remoteIds": [
                    { "id": "tt0133093", "type": 2, "sourceName": "IMDB" },
                    { "id": "603", "type": 10, "sourceName": "TheMovieDB.com" }
                ],
                "translations": {
                    "nameTranslations": [
                        { "name": "Matrix", "language": "spa" }
                    ],
                    "overviewTranslations": [
                        { "overview": "Un programador descubre la verdad.", "language": "spa" }
                    ]
                },
                "artworks": [
                    {
                        "image": "https://artworks.thetvdb.com/banners/movies/169/posters/169.jpg",
                        "type": 14,
                        "width": 1000,
                        "height": 1500,
                        "language": "eng"
                    },
                    {
                        "image": "https://artworks.thetvdb.com/banners/movies/169/backgrounds/169.jpg",
                        "type": 15,
                        "width": 1920,
                        "height": 1080,
                        "language": "eng"
                    }
                ]
            }
        })),
    )
}

async fn mock_search(
    State(state): State<MockTvdbState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, HeaderMap, Json<Value>) {
    if let Err(err) = verify_bearer(&state, &headers) {
        return err;
    }

    let filter_type = query.get("type").map(String::as_str);
    let data = match filter_type {
        Some("series") => json!([
            {
                "objectID": "series-81189",
                "tvdb_id": "81189",
                "name": "Breaking Bad",
                "type": "series",
                "year": "2008",
                "first_air_time": "2008-01-20",
                "overview": "Drama series.",
                "image_url": "https://artworks.thetvdb.com/banners/posters/81189-10.jpg",
                "primary_language": "eng",
                "status": "Ended",
                "network": "AMC",
                "remote_ids": [{ "id": "tt0903747", "type": 2, "sourceName": "IMDB" }]
            }
        ]),
        Some("movie") => json!([
            {
                "objectID": "movie-169",
                "tvdb_id": "169",
                "name": "The Matrix",
                "type": "movie",
                "year": "1999",
                "first_air_time": "1999-03-31",
                "overview": "Sci-fi classic.",
                "image_url": "https://artworks.thetvdb.com/banners/movies/169/posters/169.jpg",
                "primary_language": "eng",
                "status": "Released"
            }
        ]),
        _ => json!([
            {
                "objectID": "series-81189",
                "tvdb_id": "81189",
                "name": "Breaking Bad",
                "type": "series",
                "year": "2008"
            },
            {
                "objectID": "movie-169",
                "tvdb_id": "169",
                "name": "The Matrix",
                "type": "movie",
                "year": "1999"
            },
            {
                "objectID": "person-999",
                "tvdb_id": "999",
                "name": "Some Actor",
                "type": "person"
            }
        ]),
    };

    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({
            "status": "success",
            "data": data,
            "links": {
                "next": "https://api4.thetvdb.com/v4/search?page=1",
                "total_items": 15
            }
        })),
    )
}

async fn mock_remote_id(
    State(state): State<MockTvdbState>,
    Path(remote_id): Path<String>,
    headers: HeaderMap,
) -> (StatusCode, HeaderMap, Json<Value>) {
    if let Err(err) = verify_bearer(&state, &headers) {
        return err;
    }
    if remote_id == "tt0133093" {
        return (
            StatusCode::OK,
            rate_limit_headers(),
            Json(json!({
                "status": "success",
                "data": [{ "movie": { "id": 169 } }]
            })),
        );
    }
    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({ "status": "success", "data": [] })),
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

    // 1. Manifest verification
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

    // 2. Metadata capabilities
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
    assert!(caps.supports_episodes);
    assert!(caps.supports_artwork);
    assert!(caps.supports_search);

    // 3. Series extended metadata (/series/81189/extended)
    let show = meta_client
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
        .expect("get series metadata")
        .into_view()
        .to_owned_message()
        .metadata
        .into_option()
        .expect("series present");

    assert_eq!(show.domain, EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW));
    assert_eq!(
        show.release_status,
        EnumValue::from(ReleaseStatus::RELEASE_STATUS_FINISHED)
    );
    assert_eq!(show.release_year, Some(2008));
    assert_eq!(show.runtime_seconds, Some(47 * 60));
    assert_eq!(show.genres, vec!["Drama", "Crime"]);
    assert_eq!(show.studios, vec!["AMC", "Sony Pictures Television"]);
    assert!(
        show.titles
            .iter()
            .any(|t| t.language == "en" && t.value == "Breaking Bad")
    );
    assert!(
        show.synopses
            .iter()
            .any(|s| s.language == "de" && s.value.contains("Chemielehrer"))
    );
    assert!(
        show.external_ids
            .iter()
            .any(|e| e.provider == "tvdb" && e.value == "81189")
    );
    assert!(
        show.external_ids
            .iter()
            .any(|e| e.provider == "imdb" && e.value == "tt0903747")
    );
    assert!(
        show.external_ids
            .iter()
            .any(|e| e.provider == "tmdb" && e.value == "1396")
    );
    assert!(show.artwork.iter().any(|a| a.kind == "poster"));
    assert!(
        show.artwork
            .iter()
            .any(|a| a.kind == "backdrop" && a.url.starts_with("https://artworks.thetvdb.com/"))
    );

    // 4. Series episodes metadata (/series/81189/episodes/default)
    let all_episodes = meta_client
        .get_episodes_metadata(GetEpisodesMetadataRequest {
            external_id: MessageField::some(ExternalId {
                provider: "tvdb".into(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
                value: "81189".into(),
                ..Default::default()
            }),
            season_number: None,
            ..Default::default()
        })
        .await
        .expect("get all episodes")
        .into_view()
        .to_owned_message();
    assert_eq!(all_episodes.episodes.len(), 3);
    assert_eq!(
        all_episodes.episodes[0]
            .episode_ref
            .as_option()
            .expect("ep0 ref")
            .kind,
        EnumValue::from(EpisodeKind::EPISODE_KIND_SPECIAL)
    );

    let season_one = meta_client
        .get_episodes_metadata(GetEpisodesMetadataRequest {
            external_id: MessageField::some(ExternalId {
                provider: "tvdb".into(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
                value: "81189".into(),
                ..Default::default()
            }),
            season_number: Some(1),
            ..Default::default()
        })
        .await
        .expect("get season 1 episodes")
        .into_view()
        .to_owned_message();
    assert_eq!(season_one.episodes.len(), 2);
    let ep1 = &season_one.episodes[0];
    let ep1_ref = ep1.episode_ref.as_option().expect("ep1 ref");
    assert_eq!(ep1_ref.season_number, Some(1));
    assert_eq!(ep1_ref.episode_number, 1);
    assert_eq!(ep1_ref.absolute_number, Some(1));
    assert_eq!(ep1.runtime_seconds, Some(58 * 60));
    assert!(ep1.aired_at.is_set());
    assert!(ep1.artwork.iter().any(|a| a.kind == "still"));

    // 5. Movie extended metadata (/movies/169/extended) + IMDb remoteid resolution
    let movie = meta_client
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
        .expect("get movie metadata")
        .into_view()
        .to_owned_message()
        .metadata
        .into_option()
        .expect("movie present");
    assert_eq!(
        movie.domain,
        EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE)
    );
    assert_eq!(movie.release_year, Some(1999));
    assert_eq!(movie.runtime_seconds, Some(136 * 60));
    assert_eq!(movie.studios, vec!["Warner Bros. Pictures"]);
    assert!(
        movie
            .titles
            .iter()
            .any(|t| t.language == "es" && t.value == "Matrix")
    );
    assert!(
        movie
            .external_ids
            .iter()
            .any(|e| e.provider == "imdb" && e.value == "tt0133093")
    );
    assert!(
        movie
            .external_ids
            .iter()
            .any(|e| e.provider == "tmdb" && e.value == "603")
    );

    let movie_via_imdb = meta_client
        .get_media_metadata(GetMediaMetadataRequest {
            external_id: MessageField::some(ExternalId {
                provider: "imdb".into(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
                value: "tt0133093".into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("get movie by imdb remoteid")
        .into_view()
        .to_owned_message()
        .metadata
        .into_option()
        .expect("movie present");
    assert!(
        movie_via_imdb
            .external_ids
            .iter()
            .any(|e| e.provider == "tvdb" && e.value == "169")
    );

    // 6. BatchGetMediaMetadata
    let batch = meta_client
        .batch_get_media_metadata(BatchGetMediaMetadataRequest {
            external_ids: vec![
                ExternalId {
                    provider: "tvdb".into(),
                    domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
                    value: "81189".into(),
                    ..Default::default()
                },
                ExternalId {
                    provider: "tvdb".into(),
                    domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
                    value: "169".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        })
        .await
        .expect("batch get metadata")
        .into_view()
        .to_owned_message();
    assert_eq!(batch.items.len(), 2);

    // 7. SearchMediaMetadata (show, movie, and unspecified filtering out persons)
    let search_show = meta_client
        .search_media_metadata(SearchMediaMetadataRequest {
            domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
            query: "Breaking Bad".into(),
            release_year: Some(2008),
            page: MessageField::some(PageRequest {
                page_size: 10,
                page_token: "0".into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("search series")
        .into_view()
        .to_owned_message();
    assert_eq!(search_show.items.len(), 1);
    assert_eq!(
        search_show.items[0].domain,
        EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW)
    );
    let search_page = search_show.page.into_option().expect("page response");
    assert_eq!(search_page.next_page_token, "1");
    assert_eq!(search_page.total_size, Some(15));

    let search_multi = meta_client
        .search_media_metadata(SearchMediaMetadataRequest {
            domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_UNSPECIFIED),
            query: "Matrix".into(),
            ..Default::default()
        })
        .await
        .expect("search multi")
        .into_view()
        .to_owned_message();
    // Person item must be filtered out; series + movie remain.
    assert_eq!(search_multi.items.len(), 2);

    // Verify JWT token caching: POST /login was only invoked ONCE across all 8+ upstream RPCs!
    assert_eq!(
        state.login_count.load(Ordering::SeqCst),
        1,
        "bearer JWT must be cached and reused across requests"
    );

    // 8. Strict MEDIA_DOMAIN_ANIME rejection across EVERY metadata RPC
    let anime_ext = ExternalId {
        provider: "tvdb".into(),
        domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
        value: "81189".into(),
        ..Default::default()
    };

    let err_get = meta_client
        .get_media_metadata(GetMediaMetadataRequest {
            external_id: MessageField::some(anime_ext.clone()),
            ..Default::default()
        })
        .await
        .expect_err("must reject anime GetMediaMetadata");
    assert_eq!(err_get.code, ErrorCode::InvalidArgument);

    let err_batch = meta_client
        .batch_get_media_metadata(BatchGetMediaMetadataRequest {
            external_ids: vec![anime_ext.clone()],
            ..Default::default()
        })
        .await
        .expect_err("must reject anime BatchGetMediaMetadata");
    assert_eq!(err_batch.code, ErrorCode::InvalidArgument);

    let err_eps = meta_client
        .get_episodes_metadata(GetEpisodesMetadataRequest {
            external_id: MessageField::some(anime_ext),
            ..Default::default()
        })
        .await
        .expect_err("must reject anime GetEpisodesMetadata");
    assert_eq!(err_eps.code, ErrorCode::InvalidArgument);

    let err_search = meta_client
        .search_media_metadata(SearchMediaMetadataRequest {
            domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
            query: "Frieren".into(),
            ..Default::default()
        })
        .await
        .expect_err("must reject anime SearchMediaMetadata");
    assert_eq!(err_search.code, ErrorCode::InvalidArgument);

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
