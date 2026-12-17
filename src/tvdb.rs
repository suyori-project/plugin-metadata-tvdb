//! TheTVDB API v4 REST client, JWT token cache, and Protobuf mappers for non-anime Shows & Movies.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::buffa_types::google::protobuf::Timestamp;
use suyori_contracts::suyori::common::v1::{
    AnimeFormat, Artwork, EpisodeKind, EpisodeRef, ExternalId, LocalizedText, MediaDomain,
    ReleaseStatus,
};
use suyori_contracts::suyori::plugin::v1::{EpisodeMetadata, MediaMetadata, RateLimitBucket};
use suyori_plugin_sdk::SecretString;
use thiserror::Error;
use time::{Date, Month};
use tokio::sync::{Mutex, RwLock};

use crate::config::TvdbConfig;
use crate::service::PLUGIN_ID;

/// TVDB external ID provider identifier.
pub const TVDB_PROVIDER: &str = "tvdb";
/// IMDb external ID provider identifier.
pub const IMDB_PROVIDER: &str = "imdb";
/// TMDB external ID provider identifier.
pub const TMDB_PROVIDER: &str = "tmdb";
/// Rate-limit bucket identifier reported via `GetRateLimitStatus`.
pub const RATE_LIMIT_BUCKET_NAME: &str = "tvdb_v4";
/// Maximum batch size advertised by `GetMetadataCapabilities`.
pub const MAX_BATCH_SIZE: u32 = 20;

const DEFAULT_ARTWORK_HOST: &str = "https://artworks.thetvdb.com";
const MAX_EPISODE_PAGES: u32 = 25;

/// Live HTTP rate-limit snapshot parsed from response headers when present.
#[derive(Debug, Clone)]
pub struct RateLimitSnapshot {
    /// Quota per window.
    pub limit: u32,
    /// Remaining requests in current window.
    pub remaining: u32,
    /// Optional window reset timestamp.
    pub reset_at: Option<Timestamp>,
}

impl RateLimitSnapshot {
    /// Convert to Suyori's Protobuf [`RateLimitBucket`].
    pub fn to_proto(&self) -> RateLimitBucket {
        RateLimitBucket {
            bucket_name: RATE_LIMIT_BUCKET_NAME.to_owned(),
            limit: self.limit,
            remaining: self.remaining,
            reset_at: self
                .reset_at
                .clone()
                .map(MessageField::some)
                .unwrap_or_else(MessageField::none),
            ..Default::default()
        }
    }
}

/// Paginated TVDB response metadata.
#[derive(Debug, Clone, Default)]
pub struct PageMeta {
    /// Next page token (empty when no more pages exist).
    pub next_page_token: String,
    /// Optional total item count reported by TVDB.
    pub total_size: Option<u64>,
}

/// Errors raised while authenticating or querying the TVDB v4 REST API.
#[derive(Debug, Error)]
pub enum TvdbError {
    /// Caller supplied invalid arguments.
    #[error("invalid TVDB metadata request: {0}")]
    InvalidArgument(String),

    /// Requested media or resource was not found.
    #[error("TVDB resource not found: {0}")]
    NotFound(String),

    /// Missing or rejected TVDB v4 authentication credentials.
    #[error("TVDB authentication failed: {0}")]
    Unauthorized(String),

    /// TVDB rate limit exceeded (HTTP 429).
    #[error("TVDB rate limit exceeded: {0}")]
    RateLimited(String),

    /// Upstream HTTP transport or JSON decoding failure.
    #[error("TVDB upstream error: {0}")]
    Upstream(String),
}

#[derive(Clone)]
struct CachedToken {
    value: SecretString,
    expires_at: Instant,
}

/// Concurrency-safe, single-flight bearer JWT cache backed by `POST /login`.
#[derive(Default)]
pub struct TokenCache {
    cached: RwLock<Option<CachedToken>>,
    refresh_guard: Mutex<()>,
}

impl TokenCache {
    /// Create an empty token cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Return a valid cached JWT token, or acquire a new one via `POST /login`.
    pub async fn get_or_login(
        &self,
        client: &reqwest::Client,
        config: &TvdbConfig,
        rate_limit: &RwLock<Option<RateLimitSnapshot>>,
    ) -> Result<SecretString, TvdbError> {
        {
            let guard = self.cached.read().await;
            if let Some(entry) = guard.as_ref()
                && Instant::now() < entry.expires_at
            {
                return Ok(entry.value.clone());
            }
        }

        let _refresh_lock = self.refresh_guard.lock().await;
        {
            let guard = self.cached.read().await;
            if let Some(entry) = guard.as_ref()
                && Instant::now() < entry.expires_at
            {
                return Ok(entry.value.clone());
            }
        }

        let fresh = perform_login(client, config, rate_limit).await?;
        let expires_at = Instant::now() + config.token_ttl;
        {
            let mut guard = self.cached.write().await;
            *guard = Some(CachedToken {
                value: fresh.clone(),
                expires_at,
            });
        }
        Ok(fresh)
    }

    /// Clear the cached JWT if it still matches `failed_token` (used on HTTP 401 retry).
    pub async fn invalidate_if_matches(&self, failed_token: &SecretString) {
        let mut guard = self.cached.write().await;
        if guard
            .as_ref()
            .is_some_and(|entry| entry.value == *failed_token)
        {
            *guard = None;
        }
    }
}

/// Shared execution context for outbound TVDB v4 HTTP calls.
pub struct TvdbRequestContext<'a> {
    /// Reusable `reqwest` HTTP client.
    pub client: &'a reqwest::Client,
    /// Active TVDB configuration.
    pub config: &'a TvdbConfig,
    /// Shared bearer JWT token cache.
    pub token_cache: &'a TokenCache,
    /// Shared rate-limit snapshot updated from response headers.
    pub rate_limit: &'a RwLock<Option<RateLimitSnapshot>>,
}

#[derive(Debug, Serialize)]
struct LoginRequest<'a> {
    apikey: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pin: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct LoginData {
    token: String,
}

#[derive(Debug, Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct TvdbEnvelope<T> {
    #[serde(default)]
    data: Option<T>,
    #[serde(default)]
    links: Option<TvdbLinks>,
}

#[derive(Debug, Deserialize)]
struct TvdbLinks {
    #[serde(default)]
    next: Option<String>,
    #[serde(default)]
    total_items: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StringOrU32 {
    Num(u32),
    Text(String),
}

impl StringOrU32 {
    fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Text(s) => s.trim().parse().ok(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct TvdbNamed {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvdbTag {
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "tagName", default)]
    tag_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvdbStatus {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TvdbRemoteId {
    id: String,
    #[serde(rename = "type", default)]
    id_type: Option<u32>,
    #[serde(default)]
    source_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvdbTranslationItem {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    language: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TvdbTranslationsContainer {
    #[serde(default)]
    name_translations: Vec<TvdbTranslationItem>,
    #[serde(default)]
    overview_translations: Vec<TvdbTranslationItem>,
}

#[derive(Debug, Deserialize)]
struct TvdbArtworkNode {
    #[serde(default)]
    image: Option<String>,
    #[serde(rename = "type", default)]
    artwork_type: Option<u32>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    language: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvdbCompanies {
    #[serde(default)]
    studio: Vec<TvdbNamed>,
    #[serde(default)]
    network: Vec<TvdbNamed>,
    #[serde(default)]
    production: Vec<TvdbNamed>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TvdbSeriesExtended {
    id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    first_aired: Option<String>,
    #[serde(default)]
    last_aired: Option<String>,
    #[serde(default)]
    status: Option<TvdbStatus>,
    #[serde(default)]
    original_language: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    average_runtime: Option<u32>,
    #[serde(default)]
    score: Option<f32>,
    #[serde(default)]
    year: Option<StringOrU32>,
    #[serde(default)]
    genres: Vec<TvdbNamed>,
    #[serde(default)]
    tags: Vec<TvdbTag>,
    #[serde(default)]
    original_network: Option<TvdbNamed>,
    #[serde(default)]
    latest_network: Option<TvdbNamed>,
    #[serde(default)]
    companies: Vec<TvdbNamed>,
    #[serde(default)]
    remote_ids: Vec<TvdbRemoteId>,
    #[serde(default)]
    translations: Option<TvdbTranslationsContainer>,
    #[serde(default)]
    artworks: Vec<TvdbArtworkNode>,
    #[serde(default)]
    episodes: Vec<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct TvdbMovieRelease {
    #[serde(default)]
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TvdbMovieExtended {
    id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    year: Option<StringOrU32>,
    #[serde(default)]
    status: Option<TvdbStatus>,
    #[serde(default)]
    original_language: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    runtime: Option<u32>,
    #[serde(default)]
    score: Option<f32>,
    #[serde(rename = "first_release", default)]
    first_release: Option<TvdbMovieRelease>,
    #[serde(default)]
    releases: Vec<TvdbMovieRelease>,
    #[serde(default)]
    genres: Vec<TvdbNamed>,
    #[serde(default)]
    studios: Vec<TvdbNamed>,
    #[serde(default)]
    companies: Option<TvdbCompanies>,
    #[serde(default)]
    remote_ids: Vec<TvdbRemoteId>,
    #[serde(default)]
    translations: Option<TvdbTranslationsContainer>,
    #[serde(default)]
    artworks: Vec<TvdbArtworkNode>,
}

#[derive(Debug, Deserialize)]
struct TvdbSeriesEpisodesData {
    #[serde(default)]
    episodes: Vec<TvdbEpisodeNode>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TvdbEpisodeNode {
    id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    aired: Option<String>,
    #[serde(default)]
    runtime: Option<u32>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    number: u32,
    #[serde(default)]
    absolute_number: Option<u32>,
    #[serde(default)]
    season_number: u32,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum TvdbStatusOrString {
    Text(String),
    Obj(TvdbStatus),
}

impl TvdbStatusOrString {
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            Self::Obj(o) => o.name.as_deref(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct TvdbSearchNode {
    #[serde(default)]
    tvdb_id: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(rename = "objectID", default)]
    object_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "type", default)]
    record_type: Option<String>,
    #[serde(default)]
    year: Option<StringOrU32>,
    #[serde(default)]
    first_air_time: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    image_url: Option<String>,
    #[serde(default)]
    primary_language: Option<String>,
    #[serde(default)]
    status: Option<TvdbStatusOrString>,
    #[serde(default)]
    network: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default)]
    remote_ids: Vec<TvdbRemoteId>,
    #[serde(default)]
    translations: BTreeMap<String, String>,
    #[serde(default)]
    overviews: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct TvdbRemoteIdMatch {
    #[serde(default)]
    series: Option<TvdbIdOnly>,
    #[serde(default)]
    movie: Option<TvdbIdOnly>,
}

#[derive(Debug, Deserialize)]
struct TvdbIdOnly {
    id: u64,
}

/// Verify authentication and reachability via cached or fresh `POST /login`.
pub async fn ensure_authenticated(ctx: &TvdbRequestContext<'_>) -> Result<(), TvdbError> {
    let _token = ctx
        .token_cache
        .get_or_login(ctx.client, ctx.config, ctx.rate_limit)
        .await?;
    Ok(())
}

/// Fetch extended series or movie metadata from TVDB v4 for a non-anime domain.
pub async fn fetch_media_metadata(
    ctx: &TvdbRequestContext<'_>,
    domain: MediaDomain,
    external_id: &ExternalId,
) -> Result<MediaMetadata, TvdbError> {
    let tvdb_id = resolve_tvdb_id(ctx, domain, external_id).await?;

    match domain {
        MediaDomain::MEDIA_DOMAIN_SHOW => {
            let path = format!("/series/{tvdb_id}/extended");
            let envelope: TvdbEnvelope<TvdbSeriesExtended> =
                get_json_authed(ctx, &path, &[("meta", "translations"), ("short", "false")])
                    .await?;
            let series = envelope.data.ok_or_else(|| {
                TvdbError::NotFound(format!("TVDB series `{tvdb_id}` returned null data"))
            })?;
            Ok(map_series_extended(&series))
        }
        MediaDomain::MEDIA_DOMAIN_MOVIE => {
            let path = format!("/movies/{tvdb_id}/extended");
            let envelope: TvdbEnvelope<TvdbMovieExtended> =
                get_json_authed(ctx, &path, &[("meta", "translations"), ("short", "false")])
                    .await?;
            let movie = envelope.data.ok_or_else(|| {
                TvdbError::NotFound(format!("TVDB movie `{tvdb_id}` returned null data"))
            })?;
            Ok(map_movie_extended(&movie))
        }
        MediaDomain::MEDIA_DOMAIN_ANIME | MediaDomain::MEDIA_DOMAIN_UNSPECIFIED => {
            Err(TvdbError::InvalidArgument(
                "metadata_tvdb only supports MEDIA_DOMAIN_SHOW and MEDIA_DOMAIN_MOVIE".into(),
            ))
        }
    }
}

/// Fetch default-order episode metadata from `/series/{id}/episodes/default`.
pub async fn fetch_episodes_metadata(
    ctx: &TvdbRequestContext<'_>,
    external_id: &ExternalId,
    season_number: Option<u32>,
) -> Result<Vec<EpisodeMetadata>, TvdbError> {
    let tvdb_id = resolve_tvdb_id(ctx, MediaDomain::MEDIA_DOMAIN_SHOW, external_id).await?;
    let path = format!("/series/{tvdb_id}/episodes/default");
    let season_str = season_number.map(|s| s.to_string());

    let mut episodes = Vec::new();
    for page in 0..MAX_EPISODE_PAGES {
        let page_str = page.to_string();
        let mut params = vec![("page", page_str.as_str())];
        if let Some(ref s) = season_str {
            params.push(("season", s.as_str()));
        }

        let envelope: TvdbEnvelope<TvdbSeriesEpisodesData> =
            get_json_authed(ctx, &path, &params).await?;

        let Some(data) = envelope.data else {
            break;
        };

        if data.episodes.is_empty() {
            break;
        }

        for ep in &data.episodes {
            if let Some(target_season) = season_number
                && ep.season_number != target_season
            {
                continue;
            }
            episodes.push(map_episode_node(ep));
        }

        let has_next = envelope
            .links
            .as_ref()
            .and_then(|l| l.next.as_deref())
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        if !has_next {
            break;
        }
    }

    Ok(episodes)
}

/// Search TVDB v4 `/search` for non-anime TV series and/or movies.
pub async fn search_media(
    ctx: &TvdbRequestContext<'_>,
    domain: MediaDomain,
    query_text: &str,
    release_year: Option<u32>,
    page_index: u32,
    page_size: u32,
) -> Result<(Vec<MediaMetadata>, PageMeta), TvdbError> {
    let trimmed = query_text.trim();
    if trimmed.is_empty() {
        return Err(TvdbError::InvalidArgument(
            "search query must not be empty".into(),
        ));
    }

    let page_str = page_index.to_string();
    let limit_str = page_size.to_string();
    let year_str = release_year.map(|y| y.to_string());

    let mut params = vec![
        ("query", trimmed),
        ("page", page_str.as_str()),
        ("limit", limit_str.as_str()),
    ];
    match domain {
        MediaDomain::MEDIA_DOMAIN_SHOW => params.push(("type", "series")),
        MediaDomain::MEDIA_DOMAIN_MOVIE => params.push(("type", "movie")),
        MediaDomain::MEDIA_DOMAIN_UNSPECIFIED => {}
        MediaDomain::MEDIA_DOMAIN_ANIME => {
            return Err(TvdbError::InvalidArgument(
                "metadata_tvdb strictly rejects MEDIA_DOMAIN_ANIME".into(),
            ));
        }
    }
    if let Some(ref yr) = year_str {
        params.push(("year", yr.as_str()));
    }

    let envelope: TvdbEnvelope<Vec<TvdbSearchNode>> =
        get_json_authed(ctx, "/search", &params).await?;

    let mut items = Vec::new();
    for node in envelope.data.unwrap_or_default() {
        if let Some(mapped) = map_search_node(&node, domain) {
            items.push(mapped);
        }
    }

    let has_next = envelope
        .links
        .as_ref()
        .and_then(|l| l.next.as_deref())
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let next_page_token = if has_next {
        page_index.saturating_add(1).to_string()
    } else {
        String::new()
    };
    let total_size = envelope.links.and_then(|l| l.total_items);

    Ok((
        items,
        PageMeta {
            next_page_token,
            total_size,
        },
    ))
}

async fn resolve_tvdb_id(
    ctx: &TvdbRequestContext<'_>,
    domain: MediaDomain,
    external_id: &ExternalId,
) -> Result<u64, TvdbError> {
    let raw_val = external_id.value.trim();
    if raw_val.is_empty() {
        return Err(TvdbError::InvalidArgument(
            "external_id.value must not be empty".into(),
        ));
    }

    match external_id.provider.trim().to_ascii_lowercase().as_str() {
        "" | TVDB_PROVIDER => raw_val
            .parse::<u64>()
            .map_err(|_| TvdbError::InvalidArgument(format!("non-numeric tvdb id `{raw_val}`"))),
        IMDB_PROVIDER | TMDB_PROVIDER => find_by_remote_id(ctx, domain, raw_val).await,
        other => Err(TvdbError::InvalidArgument(format!(
            "unsupported id provider `{other}`; expected `tvdb`, `imdb`, or `tmdb`"
        ))),
    }
}

async fn find_by_remote_id(
    ctx: &TvdbRequestContext<'_>,
    domain: MediaDomain,
    remote_id: &str,
) -> Result<u64, TvdbError> {
    let path = format!("/search/remoteid/{remote_id}");
    let envelope: TvdbEnvelope<Vec<TvdbRemoteIdMatch>> = get_json_authed(ctx, &path, &[]).await?;
    let matches = envelope.data.unwrap_or_default();

    let found = matches.into_iter().find_map(|entry| match domain {
        MediaDomain::MEDIA_DOMAIN_SHOW => entry.series.map(|s| s.id),
        MediaDomain::MEDIA_DOMAIN_MOVIE => entry.movie.map(|m| m.id),
        _ => None,
    });

    found.ok_or_else(|| {
        TvdbError::NotFound(format!("no TVDB match found for remote id `{remote_id}`"))
    })
}

async fn perform_login(
    client: &reqwest::Client,
    config: &TvdbConfig,
    rate_limit: &RwLock<Option<RateLimitSnapshot>>,
) -> Result<SecretString, TvdbError> {
    let api_key = config.api_key.as_ref().ok_or_else(|| {
        TvdbError::Unauthorized(
            "TVDB API key not configured (set TVDB_API_KEY_FILE to a file:// secret path)".into(),
        )
    })?;

    let base = config.api_base.trim_end_matches('/');
    let url = format!("{base}/login");
    let body = LoginRequest {
        apikey: api_key.expose(),
        pin: config.pin.as_ref().map(|p| p.expose()),
    };

    let response = client
        .post(&url)
        .header(reqwest::header::ACCEPT, "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|err| TvdbError::Upstream(format!("TVDB /login failed: {}", err.without_url())))?;

    if let Some(snapshot) = parse_rate_limit_headers(response.headers()) {
        let mut guard = rate_limit.write().await;
        *guard = Some(snapshot);
    }

    let status = response.status();
    match status.as_u16() {
        200..=299 => {
            let envelope: TvdbEnvelope<LoginData> = response.json().await.map_err(|err| {
                TvdbError::Upstream(format!("invalid TVDB /login JSON response: {err}"))
            })?;
            let token = envelope
                .data
                .map(|d| d.token)
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .ok_or_else(|| {
                    TvdbError::Upstream("TVDB /login returned empty bearer token".into())
                })?;
            Ok(SecretString::new(token))
        }
        401 | 403 => Err(TvdbError::Unauthorized(format!(
            "TVDB /login rejected credentials with HTTP {}",
            status.as_u16()
        ))),
        429 => Err(TvdbError::RateLimited(
            "TVDB /login returned HTTP 429 Too Many Requests".into(),
        )),
        code => Err(TvdbError::Upstream(format!(
            "TVDB /login returned HTTP {code}"
        ))),
    }
}

async fn get_json_authed<T: for<'de> Deserialize<'de>>(
    ctx: &TvdbRequestContext<'_>,
    path: &str,
    query: &[(&str, &str)],
) -> Result<T, TvdbError> {
    let token = ctx
        .token_cache
        .get_or_login(ctx.client, ctx.config, ctx.rate_limit)
        .await?;

    match send_get_with_token(ctx, path, query, &token).await {
        Err(TvdbError::Unauthorized(_)) => {
            ctx.token_cache.invalidate_if_matches(&token).await;
            let refreshed = ctx
                .token_cache
                .get_or_login(ctx.client, ctx.config, ctx.rate_limit)
                .await?;
            send_get_with_token(ctx, path, query, &refreshed).await
        }
        other => other,
    }
}

async fn send_get_with_token<T: for<'de> Deserialize<'de>>(
    ctx: &TvdbRequestContext<'_>,
    path: &str,
    query: &[(&str, &str)],
    token: &SecretString,
) -> Result<T, TvdbError> {
    let base = ctx.config.api_base.trim_end_matches('/');
    let url = format!("{base}{path}");

    let mut req = ctx
        .client
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/json")
        .bearer_auth(token.expose());

    if !query.is_empty() {
        req = req.query(query);
    }

    let response = req.send().await.map_err(|err| {
        TvdbError::Upstream(format!("TVDB request failed: {}", err.without_url()))
    })?;

    if let Some(snapshot) = parse_rate_limit_headers(response.headers()) {
        let mut guard = ctx.rate_limit.write().await;
        *guard = Some(snapshot);
    }

    let status = response.status();
    match status.as_u16() {
        200..=299 => response
            .json::<T>()
            .await
            .map_err(|err| TvdbError::Upstream(format!("invalid TVDB JSON response: {err}"))),
        401 | 403 => Err(TvdbError::Unauthorized(format!(
            "TVDB API returned HTTP {}",
            status.as_u16()
        ))),
        404 => Err(TvdbError::NotFound(format!(
            "TVDB resource `{path}` not found"
        ))),
        429 => Err(TvdbError::RateLimited(
            "TVDB API returned HTTP 429 Too Many Requests".into(),
        )),
        code => Err(TvdbError::Upstream(format!(
            "TVDB API returned HTTP {code}"
        ))),
    }
}

fn map_series_extended(series: &TvdbSeriesExtended) -> MediaMetadata {
    let domain = MediaDomain::MEDIA_DOMAIN_SHOW;
    let mut external_ids = vec![make_external_id(
        TVDB_PROVIDER,
        domain,
        series.id.to_string(),
        1.0,
    )];
    append_remote_ids(&mut external_ids, &series.remote_ids, domain);

    let orig_lang = normalize_tvdb_language(series.original_language.as_deref().unwrap_or("eng"));
    let mut titles = Vec::new();
    push_unique_localized(&mut titles, &orig_lang, series.name.as_deref());
    let mut synopses = Vec::new();
    push_unique_localized(&mut synopses, &orig_lang, series.overview.as_deref());

    if let Some(translations) = &series.translations {
        for item in &translations.name_translations {
            let lang = normalize_tvdb_language(item.language.as_deref().unwrap_or_default());
            push_unique_localized(&mut titles, &lang, item.name.as_deref());
        }
        for item in &translations.overview_translations {
            let lang = normalize_tvdb_language(item.language.as_deref().unwrap_or_default());
            push_unique_localized(&mut synopses, &lang, item.overview.as_deref());
        }
    }

    let release_year = series
        .year
        .as_ref()
        .and_then(StringOrU32::as_u32)
        .or_else(|| series.first_aired.as_deref().and_then(parse_year_prefix));
    let started_at = series.first_aired.as_deref().and_then(parse_iso_date);
    let ended_at = series.last_aired.as_deref().and_then(parse_iso_date);

    let genres = dedup_names(series.genres.iter().filter_map(|g| g.name.as_deref()));
    let tags = dedup_names(
        series
            .tags
            .iter()
            .filter_map(|t| t.name.as_deref().or(t.tag_name.as_deref())),
    );
    let studios = dedup_names(
        series
            .original_network
            .iter()
            .chain(series.latest_network.iter())
            .chain(series.companies.iter())
            .filter_map(|c| c.name.as_deref()),
    );

    let artwork = map_artworks(&series.artworks, series.image.as_deref(), false);
    let total_episodes = if series.episodes.is_empty() {
        None
    } else {
        u32::try_from(series.episodes.len()).ok()
    };

    MediaMetadata {
        domain: EnumValue::from(domain),
        external_ids,
        anime_format: EnumValue::from(AnimeFormat::ANIME_FORMAT_UNSPECIFIED),
        release_status: EnumValue::from(map_tvdb_status(
            series.status.as_ref().and_then(|s| s.name.as_deref()),
        )),
        titles,
        synopses,
        release_year,
        started_at: started_at
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        ended_at: ended_at
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        total_episodes,
        runtime_seconds: series.average_runtime.map(|m| m.saturating_mul(60)),
        genres,
        tags,
        studios,
        community_score: series.score,
        artwork,
        relations: Vec::new(),
        is_adult: false,
        ..Default::default()
    }
}

fn map_movie_extended(movie: &TvdbMovieExtended) -> MediaMetadata {
    let domain = MediaDomain::MEDIA_DOMAIN_MOVIE;
    let mut external_ids = vec![make_external_id(
        TVDB_PROVIDER,
        domain,
        movie.id.to_string(),
        1.0,
    )];
    append_remote_ids(&mut external_ids, &movie.remote_ids, domain);

    let orig_lang = normalize_tvdb_language(movie.original_language.as_deref().unwrap_or("eng"));
    let mut titles = Vec::new();
    push_unique_localized(&mut titles, &orig_lang, movie.name.as_deref());
    let mut synopses = Vec::new();
    push_unique_localized(&mut synopses, &orig_lang, movie.overview.as_deref());

    if let Some(translations) = &movie.translations {
        for item in &translations.name_translations {
            let lang = normalize_tvdb_language(item.language.as_deref().unwrap_or_default());
            push_unique_localized(&mut titles, &lang, item.name.as_deref());
        }
        for item in &translations.overview_translations {
            let lang = normalize_tvdb_language(item.language.as_deref().unwrap_or_default());
            push_unique_localized(&mut synopses, &lang, item.overview.as_deref());
        }
    }

    let first_release_date = movie
        .first_release
        .as_ref()
        .and_then(|r| r.date.as_deref())
        .or_else(|| movie.releases.iter().find_map(|r| r.date.as_deref()));
    let release_year = movie
        .year
        .as_ref()
        .and_then(StringOrU32::as_u32)
        .or_else(|| first_release_date.and_then(parse_year_prefix));
    let started_at = first_release_date.and_then(parse_iso_date);

    let genres = dedup_names(movie.genres.iter().filter_map(|g| g.name.as_deref()));

    let company_names = movie.companies.as_ref().map(|c| {
        c.studio
            .iter()
            .chain(c.production.iter())
            .chain(c.network.iter())
            .filter_map(|n| n.name.as_deref())
            .collect::<Vec<_>>()
    });
    let studios = dedup_names(
        movie
            .studios
            .iter()
            .filter_map(|s| s.name.as_deref())
            .chain(company_names.into_iter().flatten()),
    );

    let artwork = map_artworks(&movie.artworks, movie.image.as_deref(), true);

    MediaMetadata {
        domain: EnumValue::from(domain),
        external_ids,
        anime_format: EnumValue::from(AnimeFormat::ANIME_FORMAT_UNSPECIFIED),
        release_status: EnumValue::from(map_tvdb_status(
            movie.status.as_ref().and_then(|s| s.name.as_deref()),
        )),
        titles,
        synopses,
        release_year,
        started_at: started_at
            .clone()
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        ended_at: started_at
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        total_episodes: None,
        runtime_seconds: movie.runtime.map(|m| m.saturating_mul(60)),
        genres,
        tags: Vec::new(),
        studios,
        community_score: movie.score,
        artwork,
        relations: Vec::new(),
        is_adult: false,
        ..Default::default()
    }
}

fn map_episode_node(ep: &TvdbEpisodeNode) -> EpisodeMetadata {
    let kind = if ep.season_number == 0 {
        EpisodeKind::EPISODE_KIND_SPECIAL
    } else {
        EpisodeKind::EPISODE_KIND_REGULAR
    };

    let mut titles = Vec::new();
    push_unique_localized(&mut titles, "en", ep.name.as_deref());

    let mut synopses = Vec::new();
    push_unique_localized(&mut synopses, "en", ep.overview.as_deref());

    let aired_at = ep.aired.as_deref().and_then(parse_iso_date);

    let mut artwork = Vec::new();
    if let Some(url) = resolve_artwork_url(ep.image.as_deref()) {
        artwork.push(Artwork {
            kind: "still".to_owned(),
            url,
            language: String::new(),
            source_plugin_id: PLUGIN_ID.to_owned(),
            ..Default::default()
        });
    }

    EpisodeMetadata {
        episode_ref: MessageField::some(EpisodeRef {
            canonical_episode_id: String::new(),
            canonical_media_id: String::new(),
            kind: EnumValue::from(kind),
            season_number: Some(ep.season_number),
            episode_number: ep.number,
            absolute_number: ep.absolute_number.filter(|&n| n > 0),
            external_ids: vec![make_external_id(
                TVDB_PROVIDER,
                MediaDomain::MEDIA_DOMAIN_SHOW,
                ep.id.to_string(),
                1.0,
            )],
            ..Default::default()
        }),
        titles,
        synopses,
        aired_at: aired_at
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        runtime_seconds: ep.runtime.map(|m| m.saturating_mul(60)),
        artwork,
        ..Default::default()
    }
}

fn map_search_node(node: &TvdbSearchNode, requested: MediaDomain) -> Option<MediaMetadata> {
    let domain = match node
        .record_type
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("series") => MediaDomain::MEDIA_DOMAIN_SHOW,
        Some("movie") => MediaDomain::MEDIA_DOMAIN_MOVIE,
        Some(_) => return None,
        None => match requested {
            MediaDomain::MEDIA_DOMAIN_SHOW | MediaDomain::MEDIA_DOMAIN_MOVIE => requested,
            _ => return None,
        },
    };

    if requested != MediaDomain::MEDIA_DOMAIN_UNSPECIFIED && domain != requested {
        return None;
    }

    let tvdb_id = extract_search_tvdb_id(node)?;
    let mut external_ids = vec![make_external_id(TVDB_PROVIDER, domain, tvdb_id, 1.0)];
    append_remote_ids(&mut external_ids, &node.remote_ids, domain);

    let primary_lang = normalize_tvdb_language(node.primary_language.as_deref().unwrap_or("eng"));
    let mut titles = Vec::new();
    push_unique_localized(&mut titles, &primary_lang, node.name.as_deref());
    for (lang, val) in &node.translations {
        let normalized = normalize_tvdb_language(lang);
        push_unique_localized(&mut titles, &normalized, Some(val.as_str()));
    }

    let mut synopses = Vec::new();
    push_unique_localized(&mut synopses, &primary_lang, node.overview.as_deref());
    for (lang, val) in &node.overviews {
        let normalized = normalize_tvdb_language(lang);
        push_unique_localized(&mut synopses, &normalized, Some(val.as_str()));
    }

    let release_year = node
        .year
        .as_ref()
        .and_then(StringOrU32::as_u32)
        .or_else(|| node.first_air_time.as_deref().and_then(parse_year_prefix));
    let started_at = node.first_air_time.as_deref().and_then(parse_iso_date);

    let mut artwork = Vec::new();
    if let Some(url) = resolve_artwork_url(node.image_url.as_deref()) {
        artwork.push(Artwork {
            kind: "poster".to_owned(),
            url,
            language: String::new(),
            source_plugin_id: PLUGIN_ID.to_owned(),
            ..Default::default()
        });
    }

    let studios = dedup_names(node.network.as_deref().into_iter());
    let genres = dedup_names(node.genres.iter().map(String::as_str));

    Some(MediaMetadata {
        domain: EnumValue::from(domain),
        external_ids,
        anime_format: EnumValue::from(AnimeFormat::ANIME_FORMAT_UNSPECIFIED),
        release_status: EnumValue::from(map_tvdb_status(
            node.status.as_ref().and_then(TvdbStatusOrString::as_str),
        )),
        titles,
        synopses,
        release_year,
        started_at: started_at
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        ended_at: MessageField::none(),
        genres,
        studios,
        artwork,
        ..Default::default()
    })
}

fn extract_search_tvdb_id(node: &TvdbSearchNode) -> Option<String> {
    if let Some(id) = node
        .tvdb_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(id.to_owned());
    }
    let fallback = node
        .id
        .as_deref()
        .or(node.object_id.as_deref())
        .map(str::trim)?;
    let stripped = fallback
        .strip_prefix("series-")
        .or_else(|| fallback.strip_prefix("movie-"))
        .unwrap_or(fallback);
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_owned())
    }
}

fn append_remote_ids(out: &mut Vec<ExternalId>, remotes: &[TvdbRemoteId], domain: MediaDomain) {
    let mut seen = BTreeSet::new();
    for remote in remotes {
        let value = remote.id.trim();
        if value.is_empty() {
            continue;
        }
        let source = remote
            .source_name
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let provider =
            if source.contains("imdb") || remote.id_type == Some(2) || value.starts_with("tt") {
                Some(IMDB_PROVIDER)
            } else if source.contains("themoviedb")
                || source.contains("tmdb")
                || matches!(remote.id_type, Some(10) | Some(12))
            {
                Some(TMDB_PROVIDER)
            } else {
                None
            };
        if let Some(prov) = provider
            && seen.insert((prov, value.to_owned()))
        {
            out.push(make_external_id(prov, domain, value.to_owned(), 0.95));
        }
    }
}

fn map_artworks(
    nodes: &[TvdbArtworkNode],
    fallback_poster: Option<&str>,
    is_movie: bool,
) -> Vec<Artwork> {
    let mut out = Vec::new();
    let mut seen_urls = BTreeSet::new();
    let mut has_poster = false;

    for node in nodes {
        let Some(url) = resolve_artwork_url(node.image.as_deref()) else {
            continue;
        };
        let kind = match (is_movie, node.artwork_type) {
            (false, Some(2)) | (true, Some(14)) => "poster",
            (false, Some(3)) | (true, Some(15)) => "backdrop",
            (false, Some(1)) | (true, Some(16)) => "banner",
            (false, Some(23)) | (true, Some(25)) => "clearlogo",
            _ => continue,
        };
        if kind == "poster" {
            has_poster = true;
        }
        if seen_urls.insert(url.clone()) {
            out.push(Artwork {
                kind: kind.to_owned(),
                url,
                width: node.width.filter(|&w| w > 0),
                height: node.height.filter(|&h| h > 0),
                language: node
                    .language
                    .as_deref()
                    .map(normalize_tvdb_language)
                    .unwrap_or_default(),
                source_plugin_id: PLUGIN_ID.to_owned(),
                ..Default::default()
            });
        }
    }

    if !has_poster
        && let Some(url) = resolve_artwork_url(fallback_poster)
        && seen_urls.insert(url.clone())
    {
        out.push(Artwork {
            kind: "poster".to_owned(),
            url,
            language: String::new(),
            source_plugin_id: PLUGIN_ID.to_owned(),
            ..Default::default()
        });
    }

    out
}

fn resolve_artwork_url(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_owned());
    }
    if trimmed.starts_with('/') {
        Some(format!("{DEFAULT_ARTWORK_HOST}{trimmed}"))
    } else {
        Some(format!("{DEFAULT_ARTWORK_HOST}/{trimmed}"))
    }
}

fn make_external_id(
    provider: &str,
    domain: MediaDomain,
    value: String,
    confidence: f32,
) -> ExternalId {
    ExternalId {
        provider: provider.to_owned(),
        domain: EnumValue::from(domain),
        value,
        confidence,
        source_plugin_id: PLUGIN_ID.to_owned(),
        ..Default::default()
    }
}

fn dedup_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for raw in names {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

fn push_unique_localized(out: &mut Vec<LocalizedText>, language: &str, value: Option<&str>) {
    let Some(val) = value.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let lang = language.trim();
    if out
        .iter()
        .any(|existing| existing.language.eq_ignore_ascii_case(lang) && existing.value == val)
    {
        return;
    }
    out.push(LocalizedText {
        language: lang.to_owned(),
        value: val.to_owned(),
        ..Default::default()
    });
}

/// Normalize TVDB ISO 639-2/3 language codes (e.g. `eng`, `spa`, `deu`) to BCP-47 tags.
pub fn normalize_tvdb_language(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "eng" => "en".to_owned(),
        "spa" => "es".to_owned(),
        "fra" | "fre" => "fr".to_owned(),
        "deu" | "ger" => "de".to_owned(),
        "ita" => "it".to_owned(),
        "por" => "pt".to_owned(),
        "jpn" => "ja".to_owned(),
        "kor" => "ko".to_owned(),
        "zho" | "chi" => "zh".to_owned(),
        "rus" => "ru".to_owned(),
        "nld" | "dut" => "nl".to_owned(),
        "pol" => "pl".to_owned(),
        "tur" => "tr".to_owned(),
        other => other.to_owned(),
    }
}

/// Map a TVDB v4 series or movie status string to Suyori's [`ReleaseStatus`].
pub fn map_tvdb_status(raw: Option<&str>) -> ReleaseStatus {
    match raw.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "continuing" | "releasing" => ReleaseStatus::RELEASE_STATUS_RELEASING,
        "ended" | "released" => ReleaseStatus::RELEASE_STATUS_FINISHED,
        "upcoming" | "announced" | "pre-production" | "filming / post-production" => {
            ReleaseStatus::RELEASE_STATUS_NOT_YET_RELEASED
        }
        "canceled" | "cancelled" => ReleaseStatus::RELEASE_STATUS_CANCELLED,
        "hiatus" => ReleaseStatus::RELEASE_STATUS_HIATUS,
        _ => ReleaseStatus::RELEASE_STATUS_UNSPECIFIED,
    }
}

fn parse_year_prefix(date: &str) -> Option<u32> {
    let year_part = date.trim().split('-').next()?;
    if year_part.len() != 4 {
        return None;
    }
    year_part.parse().ok()
}

fn parse_iso_date(raw: &str) -> Option<Timestamp> {
    let mut parts = raw.trim().split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month_num: u8 = parts.next()?.parse().ok()?;
    let day: u8 = parts.next()?.parse().ok()?;
    let month = Month::try_from(month_num).ok()?;
    let date = Date::from_calendar_date(year, month, day).ok()?;
    let dt = date.midnight().assume_utc();
    Some(Timestamp {
        seconds: dt.unix_timestamp(),
        nanos: 0,
        ..Default::default()
    })
}

fn parse_rate_limit_headers(headers: &reqwest::header::HeaderMap) -> Option<RateLimitSnapshot> {
    let limit = header_u32(headers, "x-ratelimit-limit")?;
    let remaining = header_u32(headers, "x-ratelimit-remaining").unwrap_or(0);

    let reset_at = if let Some(epoch_secs) = header_i64(headers, "x-ratelimit-reset") {
        Some(Timestamp {
            seconds: epoch_secs,
            nanos: 0,
            ..Default::default()
        })
    } else if let Some(retry_after) = header_u64(headers, "retry-after") {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        Some(Timestamp {
            seconds: i64::try_from(now.saturating_add(retry_after)).unwrap_or(i64::MAX),
            nanos: 0,
            ..Default::default()
        })
    } else {
        None
    };

    Some(RateLimitSnapshot {
        limit,
        remaining,
        reset_at,
    })
}

fn header_u32(headers: &reqwest::header::HeaderMap, name: &str) -> Option<u32> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn header_u64(headers: &reqwest::header::HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn header_i64(headers: &reqwest::header::HeaderMap, name: &str) -> Option<i64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}
